//! Skrzynia wiedzy Jarva: logika wtyczki `jarvo-wiedza` bez Pythona.
//!
//! Styk C ABI jest w `jarvo-py/src/wtyczki.rs`; ten moduł nie zawiera `unsafe`.
//! Wszystkie operacje `wiedza.NAZWA` przyjmują jeden obiekt JSON nazwanych argumentów.

pub mod czuwanie;
pub mod dokladnie;
pub mod dopytanie;
pub mod doslownie;
pub mod flota_teraz;
pub mod kom_cli;
pub mod kompilacja;
pub mod ksiega_bledow;
pub mod linki;
pub mod main_wiedzy;
pub mod mapa;
pub mod metody_ix;
pub mod metody_pm;
pub mod metody_sk;
pub mod narzedzia;
pub mod panel;
pub mod porzadki;
pub mod przed;
pub mod schemat;
pub mod sesja_omp;
pub mod swieze;
pub mod szkic;
pub mod szukanie;
pub mod tematy;
pub mod wiedza_styl;
pub mod wyciag;
pub mod zapisy;
pub mod zasiew;
pub mod zdanie;

use crate::metody_ix::tekst_wymagany;
use crate::metody_pm::stan_domyslny;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_skarbiec::indeks::Indeks;
use jarvo_skarbiec::skarbiec::Skarbiec;
use jarvo_skarbiec::wektory::KlientWektorow;

/// Wywołanie zwrotne z Rusta do cienkiego styku Pythona: `[nazwa, lista_argumentów]` -> goły JSON.
pub type Hermes<'a> = dyn Fn(&str, Value) -> Result<Value, Blad> + 'a;

/// Jeden dostawca pamięci. Haki sesji przychodzą z kilku wątków, a wyciąg po ciszy i pobranie linku trwają minuty:
/// profil jest zajęty tylko na przypomnienie i prompt, a długie operacje pracują na jego kopii.
#[derive(Debug)]
struct Instancja {
    profil: Mutex<przed::Profil>,
    wyciag: Mutex<wyciag::Wyciag>,
}

static NASTEPNY_ID: AtomicU64 = AtomicU64::new(1);
static INSTANCJE: LazyLock<Mutex<HashMap<u64, Arc<Instancja>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

static PUSTY_OBIEKT: LazyLock<Value> = LazyLock::new(|| Value::Object(Map::new()));

fn tekst_opcjonalny(mapa: &Map<String, Value>, klucz: &str) -> String {
    match mapa.get(klucz) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        Some(_) => String::new(),
    }
}

fn pod_wartosc<'a>(mapa: &'a Map<String, Value>, klucz: &str) -> Result<&'a Value, Blad> {
    match mapa.get(klucz) {
        None | Some(Value::Null) => Ok(&*PUSTY_OBIEKT),
        Some(v) if v.is_object() => Ok(v),
        Some(v) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument {klucz} musi być obiektem, jest {}", typ_pythona(v)),
        )),
    }
}

fn id_arg(mapa: &Map<String, Value>) -> Result<u64, Blad> {
    match mapa.get("id") {
        Some(Value::Number(n)) => {
            if let Some(u) = n.as_u64() {
                Ok(u)
            } else if let Some(i) = n.as_i64() {
                u64::try_from(i).map_err(|_| Blad::komunikat(Rodzaj::ZlaWartosc, "id musi być liczbą nieujemną"))
            } else {
                Err(Blad::komunikat(Rodzaj::ZlaWartosc, "id musi być liczbą całkowitą"))
            }
        }
        Some(v) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("id musi być liczbą, jest {}", typ_pythona(v)),
        )),
        None => Err(Blad::komunikat(Rodzaj::ZlyTyp, "brak argumentu: id")),
    }
}

fn limit_arg(mapa: &Map<String, Value>) -> Result<usize, Blad> {
    match mapa.get("limit") {
        None | Some(Value::Null) => Ok(5),
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                Ok(usize::try_from(i.max(0)).unwrap_or(usize::MAX))
            } else if let Some(u) = n.as_u64() {
                Ok(usize::try_from(u).unwrap_or(usize::MAX))
            } else {
                Err(Blad::komunikat(Rodzaj::ZlaWartosc, "limit musi być liczbą całkowitą"))
            }
        }
        Some(v) if prawdziwa(v) => {
            let tekst = tekst_pythona(v);
            match tekst.trim().parse::<i64>() {
                Ok(i) => Ok(usize::try_from(i.max(0)).unwrap_or(usize::MAX)),
                Err(_) => Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!("limit musi być liczbą całkowitą, jest {tekst}"),
                )),
            }
        }
        Some(_) => Ok(0),
    }
}

fn pomin_tozsamosc_arg(mapa: &Map<String, Value>) -> String {
    match mapa.get("pomin_tozsamosc") {
        Some(Value::Bool(true)) => "jarvo".to_owned(),
        Some(Value::Bool(false)) | None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        Some(_) => String::new(),
    }
}

fn skarbiec_z_mapy(mapa: &Map<String, Value>) -> Result<Skarbiec, Blad> {
    let root = tekst_wymagany(mapa, "skarbiec")?;
    let stan = match mapa.get("stan") {
        Some(Value::String(s)) if !s.is_empty() => PathBuf::from(s.as_str()),
        None | Some(Value::Null) | Some(Value::String(_)) => stan_domyslny(Path::new(root)),
        Some(v) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("argument stan musi być tekstem, jest {}", typ_pythona(v)),
            ));
        }
    };
    Skarbiec::nowy(Path::new(root), &stan)
}

fn sciezka_opcjonalna(mapa: &Map<String, Value>, klucz: &str) -> Result<Option<PathBuf>, Blad> {
    match mapa.get(klucz) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.is_empty() => Ok(None),
        Some(Value::String(s)) => Ok(Some(PathBuf::from(s.as_str()))),
        Some(v) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument {klucz} musi być ścieżką, jest {}", typ_pythona(v)),
        )),
    }
}

fn init_instancja(args: &Value, mapa: &Map<String, Value>, hermes: &Hermes<'_>) -> Result<Value, Blad> {
    let home = tekst_opcjonalny(mapa, "home");
    let sid = tekst_opcjonalny(mapa, "sid");
    let kontekst = {
        let t = tekst_opcjonalny(mapa, "kontekst");
        if t.is_empty() { "primary".to_owned() } else { t }
    };
    let platforma = tekst_opcjonalny(mapa, "platforma");
    let mut profil = przed::Profil::nowy(Path::new(home.as_str()), &sid, &kontekst, &platforma)?;
    profil.proba = przed::proba_sesji(&profil.home, &sid, hermes);
    let wyciag = Mutex::new(wyciag::Wyciag::default());
    wyciag::Wyciag::hak(&wyciag, &profil, "initialize", args, hermes)?;
    let id = NASTEPNY_ID.fetch_add(1, Ordering::Relaxed);
    let instancja = Arc::new(Instancja {
        profil: Mutex::new(profil),
        wyciag,
    });
    INSTANCJE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, instancja);
    Ok(Value::from(id))
}

fn shutdown_instancja(mapa: &Map<String, Value>) -> Result<Value, Blad> {
    let id = id_arg(mapa)?;
    let _usunieta = {
        let mut rejestr = INSTANCJE.lock().unwrap_or_else(|e| e.into_inner());
        rejestr.remove(&id)
    };
    Ok(Value::Null)
}

fn profil_metoda(mapa: &Map<String, Value>, hermes: &Hermes<'_>) -> Result<Value, Blad> {
    let nazwa = tekst_wymagany(mapa, "nazwa")?;
    if mapa.get("id").is_some_and(Value::is_null) {
        return match nazwa {
            "handle_tool_call" => Ok(serde_json::json!({"error":"skarbiec wiedzy niedostępny (brak katalogu)"})),
            "system_prompt_block" | "prefetch" | "on_pre_compress" => Ok(Value::String(String::new())),
            _ => Err(Blad::komunikat(Rodzaj::ZlaWartosc, "brak sesji dostawcy pamięci")),
        };
    }
    let id = id_arg(mapa)?;
    let args_metody_val = pod_wartosc(mapa, "args")?;
    let Some(args_metody) = args_metody_val.as_object() else {
        return Err(Blad::komunikat(Rodzaj::ZlyTyp, "argument args musi być obiektem"));
    };
    let instancja = {
        let rejestr = INSTANCJE.lock().unwrap_or_else(|e| e.into_inner());
        rejestr
            .get(&id)
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("nieznana instancja: {id}")))?
    };
    let profil = || instancja.profil.lock().unwrap_or_else(|e| e.into_inner());
    match nazwa {
        "system_prompt_block" => {
            let mut p = profil();
            let mut blok = p.system_prompt_block()?;
            // agent marki widzi tylko swój zakres, bez tematów właściciela
            if !blok.is_empty() && p.moja_marka()?.is_empty() {
                blok.push_str(&tematy::spis(&p.sk)?);
            }
            Ok(Value::String(blok))
        }
        "tekst_zapytania" => Ok(serde_json::json!(
            profil().tekst_zapytania(tekst_wymagany(args_metody, "query")?, hermes)?
        )),
        "prefetch" => {
            let query = tekst_wymagany(args_metody, "query")?;
            let session_id = tekst_opcjonalny(args_metody, "session_id");
            Ok(Value::String(profil().prefetch(query, session_id.as_str(), hermes)?))
        }
        "get_tool_schemas" => narzedzia::schemas(&profil()),
        "handle_tool_call" => {
            let tool_name = tekst_wymagany(args_metody, "tool_name")?;
            let tool_args = pod_wartosc(args_metody, "args")?;
            let mut kopia = profil().clone();
            let wynik = narzedzia::narzedzie(&mut kopia, tool_name, tool_args, hermes);
            if matches!(tool_name, "wiedza_orzeczenie" | "wiedza_zapisz") {
                profil().cache = kopia.cache; // nowe słowa właściciela kasują przypomnienie z pamięci
            }
            wynik
        }
        "on_turn_start" => {
            profil().on_turn_start(&tekst_opcjonalny(args_metody, "message"));
            Ok(Value::Null)
        }
        "on_session_switch" => {
            let nowa = tekst_opcjonalny(args_metody, "new_session_id");
            profil().on_session_switch(nowa.as_str(), hermes);
            Ok(Value::Null)
        }
        _ => {
            let kopia = profil().clone();
            wyciag::Wyciag::hak(&instancja.wyciag, &kopia, nazwa, args_metody_val, hermes)
        }
    }
}

fn hak_op(mapa: &Map<String, Value>, hermes: &Hermes<'_>) -> Result<Value, Blad> {
    let home = tekst_opcjonalny(mapa, "home");
    let nazwa = tekst_wymagany(mapa, "nazwa")?;
    let args_haka = pod_wartosc(mapa, "args")?;
    let home = Path::new(home.as_str());
    match nazwa {
        "tik_kompilacji" | "on_kanban_dispatch_tick" => narzedzia::tik_kompilacji(home, hermes),
        "karta_zamknieta" | "kanban_task_completed" => narzedzia::karta_zamknieta(home, args_haka, hermes),
        "straznik"
        | "pre_tool_call"
        | "przed_tura"
        | "po_odpowiedzi"
        | "blokada_z_budzenia"
        | "powod_needs_input"
        | "przed_zapytaniem"
        | "pre_api_request"
        | "po_zapytaniu"
        | "post_api_request"
        | "api_request_error"
        | "karta_z_bazy"
        | "_karta_z_bazy"
        | "limit_generacji"
        | "_limit_generacji"
        | "bez_etapu_oceny"
        | "_bez_etapu_oceny"
        | "sprawdz_zamkniecie_karty"
        | "_sprawdz_zamkniecie_karty"
        | "budzet_wzroku"
        | "_budzet_wzroku"
        | "budzet_researchu"
        | "_budzet_researchu"
        | "poza_zakresem_marki"
        | "_poza_zakresem_marki"
        | "zapis_w_skarbcu"
        | "_zapis_w_skarbcu"
        | "dziury_w_wyniku"
        | "_dziury_w_wyniku"
        | "numer_karty"
        | "_numer_karty"
        | "ciemne"
        | "rutyny_czekaja" => czuwanie::hak(home, nazwa, args_haka, hermes),
        _ => wyciag::hak(home, nazwa, args_haka, hermes),
    }
}

fn panel_op(mapa: &Map<String, Value>, hermes: &Hermes<'_>) -> Result<Value, Blad> {
    let sk = skarbiec_z_mapy(mapa)?;
    let dane = sciezka_opcjonalna(mapa, "dane")?;
    let operacja = tekst_wymagany(mapa, "operacja")?;
    let args_panelu = pod_wartosc(mapa, "args")?;
    let mut ix = Indeks::nowy(sk)?;
    let wynik = panel::panel(&mut ix, dane.as_deref(), operacja, args_panelu, hermes);
    ix.zamknij();
    wynik
}

fn kompiluj_op(mapa: &Map<String, Value>, hermes: &Hermes<'_>) -> Result<Value, Blad> {
    let sk = skarbiec_z_mapy(mapa)?;
    let args_kompilacji = pod_wartosc(mapa, "args")?;
    kompilacja::kompiluj(&sk, args_kompilacji, hermes)
}

fn schemat_op(mapa: &Map<String, Value>) -> Result<Value, Blad> {
    let home = tekst_opcjonalny(mapa, "home");
    let args_schematu = pod_wartosc(mapa, "args")?;
    schemat::schemat(Path::new(home.as_str()), args_schematu)
}

fn korzen_danych_op(mapa: &Map<String, Value>) -> Result<Value, Blad> {
    let home = tekst_opcjonalny(mapa, "home");
    let korzen = panel::korzen_danych(&home);
    Ok(Value::String(tekst_sciezki(&korzen)))
}

fn ocena_op(mapa: &Map<String, Value>) -> Result<Value, Blad> {
    let sk = skarbiec_z_mapy(mapa)?;
    let zestaw = match mapa.get("zestaw") {
        Some(Value::Array(a)) => a.as_slice(),
        _ => {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "zestaw to lista [{\"pytanie\": \"...\", \"wzor\": [\"ścieżka notatki\", ...]}]",
            ));
        }
    };
    let limit = limit_arg(mapa)?;
    let pomin = pomin_tozsamosc_arg(mapa);
    let mut ix = Indeks::nowy(sk)?;
    let wynik = {
        let opcje: szukanie::Szukanie<'_> = szukanie::Szukanie {
            limit,
            ..Default::default()
        };
        szukanie::ocena(&mut ix, zestaw, opcje, &pomin)
    };
    ix.zamknij();
    wynik
}

fn indeksuj_op(mapa: &Map<String, Value>) -> Result<Value, Blad> {
    let sk = skarbiec_z_mapy(mapa)?;
    let mut ix = Indeks::nowy(sk.clone())?;
    let wynik = (|| -> Result<Value, Blad> {
        let mut ostrzezenia = |tekst: &str| eprintln!("{tekst}");
        let r = ix.odswiez(false, &mut ostrzezenia)?;
        jarvo_skarbiec::indeks::zbuduj_index(&sk, &mut ix)?;
        jarvo_skarbiec::indeks::odswiez_listy_hubow(&sk, &mut ix)?;
        ix.odswiez(false, &mut ostrzezenia)?;
        if let Err(e) = ix.porzadkuj_fts() {
            eprintln!("wiedza: porządki indeksu FTS5 nieudane: {e}");
        }
        doslownie::odswiez(ix.baza()?, &sk.stan, true);
        let klient = KlientWektorow::nowy(&sk.stan, Some(120.0));
        let _ = ix.odswiez_wektory(&klient, None, 0.0)?;
        Ok(r)
    })();
    ix.zamknij();
    wynik
}

fn zapisz_szkic_op(mapa: &Map<String, Value>) -> Result<Value, Blad> {
    let sk = skarbiec_z_mapy(mapa)?;
    let args_szkicu = pod_wartosc(mapa, "args")?;
    let rel = zapisy::zapisz_szkic(&sk, args_szkicu)?;
    Ok(Value::String(rel))
}

/// Dyspozytor operacji wiedzy (`wiedza.NAZWA` albo sama `NAZWA`): waliduje nazwę i argumenty,
/// błędy API zwraca jako `Err(Blad)`.
pub fn dyspozytor(nazwa: &str, args: &Value, hermes: &Hermes<'_>) -> Result<Value, Blad> {
    let operacja = nazwa.strip_prefix("wiedza.").unwrap_or(nazwa);
    let Some(mapa) = args.as_object() else {
        return Err(Blad::komunikat(Rodzaj::ZlyTyp, "argumenty operacji muszą być obiektem"));
    };
    match operacja {
        op if op.starts_with("mapa.") => mapa::wywolaj(op, args),
        op if op.starts_with("flota_teraz.") => flota_teraz::wywolaj(op, args, hermes),
        op if op.starts_with("ksiega_bledow.") => ksiega_bledow::wywolaj(&op["ksiega_bledow.".len()..], args, hermes),
        "styl.bez_myslnikow" | "styl.bez_karty" | "styl.powitanie_bez_imienia" => {
            let tekst = tekst_wymagany(mapa, "tekst")?;
            match operacja {
                "styl.bez_myslnikow" => wiedza_styl::bez_myslnikow(tekst),
                "styl.bez_karty" => wiedza_styl::bez_karty(tekst),
                _ => wiedza_styl::powitanie_bez_imienia(tekst, tekst_wymagany(mapa, "imie")?),
            }
            .map(Value::String)
            .map_err(|e| Blad::komunikat(Rodzaj::Runtime, e.to_string()))
        }
        "schemas" => {
            let home = Path::new(tekst_wymagany(mapa, "home")?);
            let profil = przed::Profil::nowy(home, "", "primary", "")?;
            narzedzia::schemas(&profil)
        }
        "stan" => {
            let home = Path::new(tekst_wymagany(mapa, "home")?);
            Ok(Value::String(tekst_sciezki(&czuwanie::sciezki(home).1)))
        }
        "stale_hakow" => Ok(serde_json::json!({
            "MIN_TUR": wyciag::MIN_TUR, "MIN_ZNAKOW_TURY": wyciag::MIN_ZNAKOW_TURY,
            "CISZA_S": wyciag::CISZA_S, "PROBY_CISZY": wyciag::PROBY_CISZY,
            "MAX_ZNAKOW_ROZMOWY": wyciag::MAX_ZNAKOW_ROZMOWY, "POMINIETY_EKRAN": wyciag::POMINIETY_EKRAN,
            "MAX_ARSENAL": przed::MAX_ARSENAL, "MAX_PRZYPOMNIENIA": przed::MAX_PRZYPOMNIENIA,
            "BUDZET_RESEARCHU_W_ROZMOWIE": czuwanie::BUDZET_RESEARCHU_W_ROZMOWIE
        })),
        "prompt_rutyny" => Ok(Value::String(przed::prompt_rutyny(tekst_wymagany(mapa, "tekst")?))),
        "orzeczenia_obowiazujace" => {
            let sk = skarbiec_z_mapy(mapa)?;
            let pliki: Vec<(String, usize)> = serde_json::from_value(args["pliki"].clone())
                .map_err(|_| Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano par ścieżka, limit"))?;
            let (linie, uchylenia) = przed::orzeczenia_obowiazujace(&sk, &pliki)?;
            Ok(serde_json::json!([
                linie,
                uchylenia.into_iter().collect::<HashMap<_, _>>()
            ]))
        }
        op if op.starts_with("sk.") => metody_sk::wywolaj(&op[3..], args, hermes),
        op if op.starts_with("ix.") => metody_ix::wywolaj(&op[3..], args, hermes),
        op if op.starts_with("szkic.") => szkic::wywolaj(&op[6..], mapa),
        op if op.starts_with("pm.") => metody_pm::wywolaj(&op[3..], args, hermes),
        "kompilacja.stale" => Ok(serde_json::json!({
            "LIMIT_SZKICOW": kompilacja::LIMIT_SZKICOW,
            "LIMIT_NOTATEK": kompilacja::LIMIT_NOTATEK,
            "LIMIT_TRESCI": kompilacja::LIMIT_TRESCI,
            "LIMIT_AWARII": kompilacja::LIMIT_AWARII,
            "LIMIT_PROB": kompilacja::LIMIT_PROB,
            "ROWNOLEGLE": kompilacja::ROWNOLEGLE,
            "SYSTEM": kompilacja::SYSTEM,
            "SYSTEM_KLUCZE": kompilacja::SYSTEM_KLUCZE
        })),
        "kompilacja.orzeczenia"
        | "kompilacja.szkice"
        | "kompilacja.sprzatnij_zrobione"
        | "kompilacja.cel_kompilacji"
        | "kompilacja.wlasny_format"
        | "kompilacja.bliska_notatka" => kompilacja::metoda(&skarbiec_z_mapy(mapa)?, operacja, args, hermes),
        op if op.starts_with("kompilacja.") => kom_cli::wywolaj(op, args, hermes),
        "schemat.schema" => Ok(serde_json::json!([schemat::schemat_narzedzia(), schemat::MAX_ZNAKOW])),
        "schemat.rozmiar" => Ok(serde_json::json!(schemat::rozmiar(tekst_wymagany(mapa, "svg")?)?)),
        "schemat.wymiary" => Ok(serde_json::json!(schemat::wymiary(tekst_wymagany(mapa, "svg")?)?)),
        "schemat.strona" => {
            let bok = |k| {
                args.get(k)
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "nieprawidłowy wymiar schematu"))
            };
            schemat::strona(tekst_wymagany(mapa, "svg")?, bok("w")?, bok("h")?).map(Value::String)
        }
        "schemat.slug" => Ok(Value::String(schemat::slug(tekst_wymagany(mapa, "tekst")?))),
        "schemat.chromium" => Ok(Value::from(schemat::chromium())),
        "schemat.renderuj" => {
            let plik = schemat::renderuj(
                tekst_wymagany(mapa, "svg")?,
                tekst_wymagany(mapa, "tytul")?,
                Path::new(tekst_wymagany(mapa, "katalog")?),
                args.get("przegladarka").and_then(Value::as_str),
            )?;
            Ok(Value::String(tekst_sciezki(&plik)))
        }
        "schemat.pelny_png" => Ok(Value::Bool(schemat::pelny_png(Path::new(tekst_wymagany(
            mapa, "plik",
        )?)))),
        "schemat.katalog" => {
            let katalog = schemat::katalog_schematow(sciezka_opcjonalna(mapa, "home")?.as_deref())?;
            Ok(Value::String(tekst_sciezki(&katalog)))
        }
        "main" => {
            let zly_typ = || Blad::komunikat(Rodzaj::ZlyTyp, "argv musi być listą napisów");
            let argv = args["argv"]
                .as_array()
                .ok_or_else(zly_typ)?
                .iter()
                .map(|v| v.as_str().map(str::to_owned).ok_or_else(zly_typ))
                .collect::<Result<Vec<_>, _>>()?;
            main_wiedzy::uruchom(&argv, hermes).map(Value::from)
        }
        "init" => init_instancja(args, mapa, hermes),
        "shutdown" => shutdown_instancja(mapa),
        "profil" => profil_metoda(mapa, hermes),
        "hak" => hak_op(mapa, hermes),
        "panel" => panel_op(mapa, hermes),
        "kompiluj" => kompiluj_op(mapa, hermes),
        "schemat" => schemat_op(mapa),
        "schemat_narzedzia" => Ok(schemat::schemat_narzedzia()),
        "korzen_danych" => korzen_danych_op(mapa),
        "ocena" => ocena_op(mapa),
        "indeksuj" => indeksuj_op(mapa),
        "zapisz_szkic" => zapisz_szkic_op(mapa),
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana operacja wiedzy: {nazwa}"),
        )),
    }
}
