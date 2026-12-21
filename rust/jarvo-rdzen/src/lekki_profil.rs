//! Lekki profil Jarva (`profiles/jarvo-lekki`) dla małych modeli lokalnych (odpowiedź w sekundach).
//!
//! Jedna brama Hermesa (`gateway.multiplex_profiles: true`) obsługuje każdy profil w `<dane>/profiles/<nazwa>` pod
//! prefiksem `/p/<nazwa>/…` (w tym `jarvo-lekki`), o ile ma `config.yaml` i własny `API_SERVER_KEY` w `.env`.
//! Profil lekki nie jest agentem floty (nie ma go w `fleet.yaml` ani na tablicy zadań):
//! - krótki `SOUL.md` (ok. 120 tokenów);
//! - zero zestawów narzędzi (`platform_toolsets.api_server: []`);
//! - wyłączona pamięć, profil użytkownika, sonda środowiska, protokół bota i wytyczne narzędziowe;
//! - brak `memory.provider`; z wtyczek tylko `jarvo-styl` (dowiązana w `plugins/`): styl odpowiedzi (bez myślników),
//!   bez pamięci, przypomnień i zgód;
//! - `terminal.cwd` w katalogu profilu (brak `AGENTS.md`);
//! - `providers.local-ai.extra_body` ogranicza długość odpowiedzi (`max_tokens: 1024`) i wyłącza myślenie
//!   (`chat_template_kwargs.enable_thinking: false`, `reasoning_budget: 0`), obok `agent.reasoning_effort: none`.
//!
//! Sąsiad z umowy (`jarvo.local_ai`) nie jest jeszcze w rdzeniu: wiązanie Pythona woła jego prawdziwy moduł przez
//! interfejs zwrotny `Sasiad`. Zapis, uprawnienia i dowiązania idą przez `przenosne`.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona};
use crate::przenosne::{self, Kodowanie};
use crate::sciezki::Uklad;
use crate::system;

/// Nazwa profilu lekkiego.
pub const PROFIL: &str = "jarvo-lekki";
/// Wtyczka stylu odpowiedzi (bez myślników), jedyna ładowana w profilu lekkim.
pub const WTYCZKA_STYLU: &str = "jarvo-styl";
/// Hermes daje wtyczce 10 s na import i register(), a spóźnioną pomija do restartu bramy; 120 s mieści start pod
/// obciążeniem.
pub const CZAS_LADOWANIA_WTYCZKI_S: i64 = 120;
/// Limit długości odpowiedzi małego modelu.
pub const MAKS_TOKENOW_ODPOWIEDZI: i64 = 1024;

/// Krótka instrukcja profilu lekkiego (SOUL.md).
pub const SOUL: &str = "\
# Jarvo (tryb lekki)

Jesteś Jarvo, osobistym asystentem właściciela w aplikacji Jarvo.
Odpowiadasz po polsku (albo w języku wiadomości właściciela), krótko, rzeczowo i naturalnie.
Działasz w trybie lekkim na lokalnym modelu: odpowiadasz bezpośrednio na pytania, pomagasz myśleć,
redagować i planować, bez uruchamiania narzędzi i bez delegowania zadań do innych agentów floty.
Gdy właściciel prosi o pracę floty, operacje na plikach, terminalu, ekranie lub w internecie,
napisz wprost jednym zdaniem, że wymaga to przełączenia na tryb pełny (`/tryb pelny`) albo modelu w chmurze.
";

/// Podpowiedź platformy `api_server` (Markdown działa).
pub const WSKAZOWKA_PLATFORMY: &str = "Rozmawiasz z właścicielem w aplikacji Jarvo (Markdown działa).";

/// Operacje spoza rdzenia: sąsiad `jarvo.local_ai` i `secrets.token_hex`. Wiązanie Pythona woła prawdziwe moduły
/// przez PyO3, a testy rdzenia podstawiają własną atrapę.
pub trait Sasiad {
    /// Błąd operacji sąsiada: błąd rdzenia albo wyjątek Pythona.
    type Blad: From<Blad>;

    /// `secrets.token_hex(n)`.
    fn token_hex(&mut self, n: usize) -> Result<String, Self::Blad>;
    /// `local_ai.NAZWA`.
    fn nazwa_local_ai(&mut self) -> Result<String, Self::Blad>;
    /// `local_ai.ADRES`.
    fn adres_local_ai(&mut self) -> Result<String, Self::Blad>;
    /// `local_ai.KLUCZ`.
    fn klucz_local_ai(&mut self) -> Result<String, Self::Blad>;
    /// `local_ai.ustawienie(u)`.
    fn ustawienie_local_ai(&mut self, u: &Uklad) -> Result<Value, Self::Blad>;
    /// `local_ai.model_zapasowy(u, d, lista)`.
    fn model_zapasowy_local_ai(
        &mut self,
        u: &Uklad,
        d: &Value,
        lista: Option<&Value>,
    ) -> Result<Value, Self::Blad>;
    /// `local_ai.wpis(d, lista)`.
    fn wpis_local_ai(&mut self, d: &Value, lista: Option<&Value>) -> Result<Value, Self::Blad>;
}

fn zlacz(p: &Path, element: &str) -> PathBuf {
    system::pathlib(p.join(element).as_os_str())
}

fn zlacz_wiele(p: &Path, elementy: &[&str]) -> PathBuf {
    let mut wynik = p.to_path_buf();
    for element in elementy {
        wynik.push(element);
    }
    system::pathlib(wynik.as_os_str())
}

fn tekst_sciezki(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn as_posix(p: &Path) -> String {
    #[cfg(windows)]
    {
        p.to_string_lossy().replace('\\', "/")
    }
    #[cfg(not(windows))]
    {
        p.to_string_lossy().into_owned()
    }
}

fn jest_plikiem(p: &Path) -> bool {
    fs::metadata(p).is_ok_and(|m| m.is_file())
}

fn jest_katalogiem(p: &Path) -> bool {
    fs::metadata(p).is_ok_and(|m| m.is_dir())
}

fn czytaj_katalog(p: &Path) -> Result<Vec<PathBuf>, Blad> {
    let wpisy = fs::read_dir(p).map_err(|e| Blad::systemu(e, p))?;
    let mut wynik = Vec::new();
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| Blad::systemu(e, p))?;
        wynik.push(system::pathlib(wpis.path().as_os_str()));
    }
    Ok(wynik)
}

fn czy_oserror(blad: &Blad) -> bool {
    match blad {
        Blad::System { .. } => true,
        Blad::Komunikat { rodzaj, .. } => matches!(
            rodzaj,
            Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety
        ),
        _ => false,
    }
}

fn czytaj_jesli_plik(p: &Path) -> Result<Option<String>, Blad> {
    if !jest_plikiem(p) {
        return Ok(None);
    }
    przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10).map(Some)
}

fn slownik(pary: Vec<(&str, Value)>) -> Value {
    let mut mapa = Map::new();
    for (klucz, wartosc) in pary {
        mapa.insert(klucz.to_owned(), wartosc);
    }
    Value::Object(mapa)
}

fn napis(s: &str) -> Value {
    Value::String(s.to_owned())
}

fn pole_prawdziwe(v: &Value, klucz: &str) -> bool {
    match v {
        Value::Object(mapa) => mapa.get(klucz).is_some_and(|w| prawdziwa(w)),
        _ => false,
    }
}

fn json_napis(s: &str) -> String {
    dumps(&napis(s), false, false, None)
}

fn prosty_klucz(k: &str) -> bool {
    !k.is_empty()
        && k.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// `_yaml_skalar(v)` z Pythona: `null`, `true`/`false`, liczba bez cudzysłowów, inaczej `json.dumps(str(v))`.
fn yaml_skalar(v: &Value) -> String {
    match v {
        Value::Null => "null".to_owned(),
        Value::Bool(true) => "true".to_owned(),
        Value::Bool(false) => "false".to_owned(),
        Value::Number(_) => tekst_pythona(v),
        Value::String(s) => json_napis(s),
        Value::Array(_) | Value::Object(_) => json_napis(&tekst_pythona(v)),
    }
}

/// `_yaml_klucz(k)` z Pythona: prosty klucz bez zmian, inaczej `json.dumps(k, ensure_ascii=False)`.
fn yaml_klucz(k: &str) -> String {
    if prosty_klucz(k) {
        k.to_owned()
    } else {
        json_napis(k)
    }
}

/// `_yaml_linie(val, wciecie)` z Pythona.
fn yaml_linie(val: &Value, wciecie: i64) -> Vec<String> {
    let pref = "  ".repeat(usize::try_from(wciecie).unwrap_or(0));
    match val {
        Value::Object(mapa) => {
            if mapa.is_empty() {
                return vec![format!("{pref}{{}}")];
            }
            let mut wynik = Vec::new();
            for (klucz, wartosc) in mapa {
                let kk = yaml_klucz(klucz);
                let zlozony = match wartosc {
                    Value::Object(w) => !w.is_empty(),
                    Value::Array(w) => !w.is_empty(),
                    _ => false,
                };
                if zlozony {
                    wynik.push(format!("{pref}{kk}:"));
                    wynik.extend(yaml_linie(wartosc, wciecie + 1));
                } else {
                    match wartosc {
                        Value::Object(_) => wynik.push(format!("{pref}{kk}: {{}}")),
                        Value::Array(_) => wynik.push(format!("{pref}{kk}: []")),
                        _ => wynik.push(format!("{pref}{kk}: {}", yaml_skalar(wartosc))),
                    }
                }
            }
            wynik
        }
        Value::Array(lista) => {
            if lista.is_empty() {
                return vec![format!("{pref}[]")];
            }
            let mut wynik = Vec::new();
            for element in lista {
                let zlozony = match element {
                    Value::Object(w) => !w.is_empty(),
                    Value::Array(w) => !w.is_empty(),
                    _ => false,
                };
                if zlozony {
                    wynik.push(format!("{pref}-"));
                    wynik.extend(yaml_linie(element, wciecie + 1));
                } else {
                    wynik.push(format!("{pref}- {}", yaml_skalar(element)));
                }
            }
            wynik
        }
        _ => vec![format!("{pref}{}", yaml_skalar(val))],
    }
}

/// `katalog(u)`: `<dane>/profiles/jarvo-lekki`.
pub fn katalog(u: &Uklad) -> PathBuf {
    zlacz_wiele(&u.dane, &["profiles", PROFIL])
}

/// `wpis_local_ai(d, lista)`: wpis `providers.local-ai` z `extra_body` ograniczającym odpowiedź i wyłączającym
/// myślenie.
pub fn wpis_local_ai<S: Sasiad>(sasiad: &mut S, d: &Value, lista: Option<&Value>) -> Result<Value, S::Blad> {
    let mut baza = if prawdziwa(d) {
        sasiad.wpis_local_ai(d, lista)?
    } else {
        let mut mapa = Map::new();
        mapa.insert("name".to_owned(), napis(&sasiad.nazwa_local_ai()?));
        mapa.insert("base_url".to_owned(), napis(&sasiad.adres_local_ai()?));
        mapa.insert("api_mode".to_owned(), napis("chat_completions"));
        mapa.insert("discover_models".to_owned(), Value::Bool(true));
        mapa.insert("enabled".to_owned(), Value::Bool(false));
        Value::Object(mapa)
    };
    let extra = slownik(vec![
        ("max_tokens", Value::from(MAKS_TOKENOW_ODPOWIEDZI)),
        (
            "chat_template_kwargs",
            slownik(vec![("enable_thinking", Value::Bool(false))]),
        ),
        ("reasoning_budget", Value::from(0)),
    ]);
    match &mut baza {
        Value::Object(mapa) => {
            mapa.insert("extra_body".to_owned(), extra);
        }
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!(
                    "'{}' object does not support item assignment",
                    typ_pythona(inne)
                ),
            )
            .into());
        }
    }
    Ok(baza)
}

/// `konfig_dict(u, *, d_local_ai=None, lista=None)`: pełna struktura `config.yaml` profilu lekkiego.
pub fn konfig_dict<S: Sasiad>(
    sasiad: &mut S,
    u: &Uklad,
    d_local_ai: Option<&Value>,
    lista: Option<&Value>,
) -> Result<Value, S::Blad> {
    let d = match d_local_ai {
        Some(d) => d.clone(),
        None => sasiad.ustawienie_local_ai(u)?,
    };
    let wlaczony = pole_prawdziwe(&d, "wlaczony");
    let lista_ = match lista {
        Some(l) if !l.is_null() => Some(l.clone()),
        _ => {
            if wlaczony {
                None
            } else {
                Some(Value::Object(Map::new()))
            }
        }
    };
    let lista_dla_modelu = lista_.as_ref().filter(|l| l.is_object());
    let lista_dla_wpisu = match &lista_ {
        Some(l) if l.is_object() => l.clone(),
        _ => Value::Object(Map::new()),
    };
    let model_surowy = sasiad.model_zapasowy_local_ai(u, &d, lista_dla_modelu)?;
    let model = if prawdziwa(&model_surowy) {
        model_surowy
    } else {
        napis("local-model")
    };
    let kat = as_posix(&katalog(u));
    let klucz_modelu = sasiad.klucz_local_ai()?;
    let model_wartosc = slownik(vec![("provider", napis(&klucz_modelu)), ("default", model)]);
    let klucz_dostawcy = sasiad.klucz_local_ai()?;
    let wpis = wpis_local_ai(sasiad, &d, Some(&lista_dla_wpisu))?;
    let mut providers = Map::new();
    providers.insert(klucz_dostawcy, wpis);
    let agent = slownik(vec![
        ("reasoning_effort", napis("none")),
        ("max_turns", Value::from(4)),
        ("execution_guidance", Value::Bool(false)),
        ("task_completion_guidance", Value::Bool(false)),
        ("parallel_tool_call_guidance", Value::Bool(false)),
        ("tool_use_enforcement", Value::Bool(false)),
        ("environment_probe", Value::Bool(false)),
        ("bot_mode_protocol", Value::Bool(false)),
        ("stall_guards", Value::Bool(false)),
    ]);
    let pamiec = slownik(vec![
        ("memory_enabled", Value::Bool(false)),
        ("user_profile_enabled", Value::Bool(false)),
    ]);
    let skills = slownik(vec![("creation_nudge_interval", Value::from(0))]);
    let platform_toolsets = slownik(vec![("api_server", Value::Array(Vec::new()))]);
    let podpowiedz = slownik(vec![("replace", napis(WSKAZOWKA_PLATFORMY))]);
    let platform_hints = slownik(vec![("api_server", podpowiedz)]);
    let terminal = slownik(vec![("backend", napis("local")), ("cwd", napis(&kat))]);
    let security = slownik(vec![("protected_instruction_files", Value::Bool(false))]);
    let updates = slownik(vec![("check", Value::Bool(false))]);
    let plugins = slownik(vec![
        ("enabled", Value::Array(vec![napis(WTYCZKA_STYLU)])),
        ("load_timeout_seconds", Value::from(CZAS_LADOWANIA_WTYCZKI_S)),
    ]);
    Ok(slownik(vec![
        ("model", model_wartosc),
        ("providers", Value::Object(providers)),
        ("agent", agent),
        ("memory", pamiec),
        ("skills", skills),
        ("platform_toolsets", platform_toolsets),
        ("platform_hints", platform_hints),
        ("terminal", terminal),
        ("security", security),
        ("updates", updates),
        ("plugins", plugins),
    ]))
}

/// `konfig_yaml(u, *, d_local_ai=None, lista=None)`: pełna treść `config.yaml` z nagłówkiem.
pub fn konfig_yaml<S: Sasiad>(
    sasiad: &mut S,
    u: &Uklad,
    d_local_ai: Option<&Value>,
    lista: Option<&Value>,
) -> Result<String, S::Blad> {
    const NAGLOWEK: &str = "# Profil pomocniczy trybu lekkiego (jarvo/lekki_profil.py): nie jest agentem floty.\n# Krótka instrukcja, zero narzędzi, bez pamięci i skilli, wyłączone myślenie i limit max_tokens.\n";
    let cfg = konfig_dict(sasiad, u, d_local_ai, lista)?;
    let linie = yaml_linie(&cfg, 0);
    let mut wynik = String::from(NAGLOWEK);
    wynik.push_str(&linie.join("\n"));
    wynik.push('\n');
    Ok(wynik)
}

/// Zapis atomowy tylko przy innej treści; `chron` ustawia dostęp tylko dla właściciela (`.env`).
fn zapisz_jesli_inny(plik: &Path, tresc: &str, chron: bool) -> Result<bool, Blad> {
    match czytaj_jesli_plik(plik) {
        Ok(Some(tekst)) if tekst == tresc => return Ok(false),
        Ok(_) => {}
        Err(e) if czy_oserror(&e) => {}
        Err(e) => return Err(e),
    }
    przenosne::zapisz_atomowo(plik, tresc.as_bytes(), None, 20)?;
    if chron {
        match przenosne::chron(plik, Some(false)) {
            Ok(()) => {}
            Err(e) if czy_oserror(&e) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

fn znajdz_linie<'a>(
    tekst: &'a str,
    prefiks: &str,
    wymagaj_reszty: bool,
) -> Option<(usize, usize, &'a str)> {
    let mut start = 0;
    loop {
        let koniec = tekst[start..]
            .find('\n')
            .map(|i| start + i)
            .unwrap_or(tekst.len());
        let linia = &tekst[start..koniec];
        if let Some(reszta) = linia.strip_prefix(prefiks)
            && (!wymagaj_reszty || !reszta.is_empty())
        {
            return Some((start, koniec, reszta));
        }
        if koniec == tekst.len() {
            return None;
        }
        start = koniec + 1;
    }
}

fn klucz_api_obecny(tekst: &str) -> bool {
    tekst.split('\n').any(|linia| {
        linia
            .strip_prefix("API_SERVER_KEY=")
            .is_some_and(|reszta| reszta.chars().count() >= 16)
    })
}

fn zamien_pierwsza_linie(tekst: &str, prefiks: &str, nowa: &str) -> Option<String> {
    let (start, koniec, _) = znajdz_linie(tekst, prefiks, true)?;
    let mut wynik = String::with_capacity(tekst.len() + nowa.len());
    wynik.push_str(&tekst[..start]);
    wynik.push_str(nowa);
    wynik.push_str(&tekst[koniec..]);
    Some(wynik)
}

/// `_zapewnij_env(u, kat, d)`: własny `API_SERVER_KEY` w `.env` profilu i synchronizacja `LOCAL_AI_API_KEY` z
/// `<dane>/.env`, gdy serwer lokalny wymaga klucza.
fn zapewnij_env<S: Sasiad>(
    sasiad: &mut S,
    u: &Uklad,
    kat: &Path,
    d: &Value,
) -> Result<bool, S::Blad> {
    let plik = zlacz(kat, ".env");
    let tekst = match czytaj_jesli_plik(&plik) {
        Ok(Some(t)) => t,
        Ok(None) => String::new(),
        Err(e) if czy_oserror(&e) => String::new(),
        Err(e) => return Err(e.into()),
    };
    let mut nowy = tekst.clone();
    if !klucz_api_obecny(&nowy) {
        if !nowy.is_empty() && !nowy.ends_with('\n') {
            nowy.push('\n');
        }
        nowy.push_str("API_SERVER_KEY=");
        nowy.push_str(&sasiad.token_hex(32)?);
        nowy.push('\n');
    }
    if pole_prawdziwe(d, "z_kluczem") {
        let glowny = zlacz(&u.dane, ".env");
        let g_tekst = match czytaj_jesli_plik(&glowny) {
            Ok(Some(t)) => t,
            Ok(None) => String::new(),
            Err(e) if czy_oserror(&e) => String::new(),
            Err(e) => return Err(e.into()),
        };
        if let Some((_, _, grupa)) = znajdz_linie(&g_tekst, "LOCAL_AI_API_KEY=", true) {
            let linia = format!("LOCAL_AI_API_KEY={grupa}");
            if znajdz_linie(&nowy, "LOCAL_AI_API_KEY=", true).is_some() {
                if let Some(zmieniony) = zamien_pierwsza_linie(&nowy, "LOCAL_AI_API_KEY=", &linia) {
                    nowy = zmieniony;
                }
            } else {
                if !nowy.is_empty() && !nowy.ends_with('\n') {
                    nowy.push('\n');
                }
                nowy.push_str(&linia);
                nowy.push('\n');
            }
        }
    }
    if nowy == tekst {
        return Ok(false);
    }
    zapisz_jesli_inny(&plik, &nowy, true).map_err(Into::into)
}

/// `zapewnij(u, *, d_local_ai=None, lista=None)`: tworzy albo aktualizuje katalog profilu lekkiego (SOUL.md,
/// config.yaml, .env, dowiązanie wtyczki stylu, sprzątanie obcych dowiązań wtyczek).
pub fn zapewnij<S: Sasiad>(
    sasiad: &mut S,
    u: &Uklad,
    d_local_ai: Option<&Value>,
    lista: Option<&Value>,
) -> Result<Value, S::Blad> {
    let kat = katalog(u);
    let plik_config = zlacz(&kat, "config.yaml");
    let utworzony = !jest_plikiem(&plik_config);
    let d = match d_local_ai {
        Some(d) => d.clone(),
        None => sasiad.ustawienie_local_ai(u)?,
    };
    let mut zmieniony = false;
    zmieniony |= zapisz_jesli_inny(&zlacz(&kat, "SOUL.md"), SOUL, false)?;
    let konfig = konfig_yaml(sasiad, u, Some(&d), lista)?;
    zmieniony |= zapisz_jesli_inny(&plik_config, &konfig, false)?;
    zmieniony |= zapewnij_env(sasiad, u, &kat, &d)?;
    let wtyczka = zlacz_wiele(&u.dane, &["plugins", WTYCZKA_STYLU]);
    if jest_katalogiem(&wtyczka) {
        let link = zlacz_wiele(&kat, &["plugins", WTYCZKA_STYLU]);
        match przenosne::ustaw_dowiazanie(&link, &wtyczka) {
            Ok(zmiana) => zmieniony |= zmiana,
            Err(e) if czy_oserror(&e) => {}
            Err(e) => return Err(e.into()),
        }
    }
    let wtyczki = zlacz(&kat, "plugins");
    if jest_katalogiem(&wtyczki) {
        for p in czytaj_katalog(&wtyczki)? {
            let nazwa = system::nazwa(&p).to_string_lossy().into_owned();
            if nazwa != WTYCZKA_STYLU && przenosne::jest_dowiazaniem(&p) {
                match przenosne::usun_dowiazanie(&p) {
                    Ok(()) => zmieniony = true,
                    Err(e) if czy_oserror(&e) => {}
                    Err(e) => return Err(e.into()),
                }
            }
        }
    }
    Ok(slownik(vec![
        ("profil", napis(PROFIL)),
        ("katalog", napis(&tekst_sciezki(&kat))),
        ("utworzony", Value::Bool(utworzony)),
        ("zmieniony", Value::Bool(zmieniony)),
    ]))
}

#[cfg(test)]
mod testy {
    use std::fs;

    use serde_json::{Value, json};

    use super::*;
    use crate::przenosne as przenosne_rdzen;
    use crate::testowe::Katalog;

    struct SasiadTestowy {
        nazwa: String,
        adres: String,
        klucz: String,
        ustawienie: Value,
        model: Value,
        wpis: Value,
        token: String,
        tokeny: usize,
        ustawienia_ai: usize,
        wpis_wywolania: Vec<(Value, Option<Value>)>,
        model_wywolania: Vec<(Value, Option<Value>)>,
    }

    impl SasiadTestowy {
        fn nowy() -> Self {
            SasiadTestowy {
                nazwa: "Local AI".to_owned(),
                adres: "http://127.0.0.1:18080/v1".to_owned(),
                klucz: "local-ai".to_owned(),
                ustawienie: json!({}),
                model: json!("qwen3-1-7b"),
                wpis: json!({
                    "name": "Local AI",
                    "base_url": "http://127.0.0.1:18080/v1",
                    "api_mode": "chat_completions",
                    "discover_models": true,
                    "enabled": true,
                }),
                token: "0123456789abcdef".repeat(4),
                tokeny: 0,
                ustawienia_ai: 0,
                wpis_wywolania: Vec::new(),
                model_wywolania: Vec::new(),
            }
        }
    }

    impl Sasiad for SasiadTestowy {
        type Blad = Blad;

        fn token_hex(&mut self, n: usize) -> Result<String, Blad> {
            assert_eq!(n, 32);
            self.tokeny += 1;
            Ok(self.token.clone())
        }

        fn nazwa_local_ai(&mut self) -> Result<String, Blad> {
            Ok(self.nazwa.clone())
        }

        fn adres_local_ai(&mut self) -> Result<String, Blad> {
            Ok(self.adres.clone())
        }

        fn klucz_local_ai(&mut self) -> Result<String, Blad> {
            Ok(self.klucz.clone())
        }

        fn ustawienie_local_ai(&mut self, _u: &Uklad) -> Result<Value, Blad> {
            self.ustawienia_ai += 1;
            Ok(self.ustawienie.clone())
        }

        fn model_zapasowy_local_ai(
            &mut self,
            _u: &Uklad,
            d: &Value,
            lista: Option<&Value>,
        ) -> Result<Value, Blad> {
            self.model_wywolania.push((d.clone(), lista.cloned()));
            Ok(self.model.clone())
        }

        fn wpis_local_ai(&mut self, d: &Value, lista: Option<&Value>) -> Result<Value, Blad> {
            self.wpis_wywolania.push((d.clone(), lista.cloned()));
            Ok(self.wpis.clone())
        }
    }

    fn uklad(root: &Path) -> Uklad {
        Uklad::z_pol([
            root.to_path_buf(),
            root.join("program"),
            root.join("dane"),
            root.join("stan"),
            root.join("logi"),
            root.join("cache"),
            root.join("build"),
        ])
    }

    #[test]
    fn katalog_profilu_lekkiego() {
        let k = Katalog::nowy();
        let u = uklad(k.sciezka());
        assert_eq!(
            katalog(&u),
            k.sciezka()
                .join("dane")
                .join("profiles")
                .join(PROFIL)
        );
    }

    #[test]
    fn wpis_local_ai_z_local_ai_i_extra_body() {
        let mut s = SasiadTestowy::nowy();
        let d = json!({"wlaczony": true, "z_kluczem": true});
        let lista = json!({"qwen3-1-7b": {"context_length": 65536}});
        let w = wpis_local_ai(&mut s, &d, Some(&lista)).unwrap();
        assert_eq!(w["name"], json!("Local AI"));
        assert_eq!(w["base_url"], json!("http://127.0.0.1:18080/v1"));
        assert_eq!(w["enabled"], json!(true));
        assert_eq!(
            w["extra_body"]["max_tokens"],
            json!(MAKS_TOKENOW_ODPOWIEDZI)
        );
        assert_eq!(
            w["extra_body"]["chat_template_kwargs"],
            json!({"enable_thinking": false})
        );
        assert_eq!(w["extra_body"]["reasoning_budget"], json!(0));
        let klucze: Vec<&str> = w["extra_body"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            klucze,
            vec!["max_tokens", "chat_template_kwargs", "reasoning_budget"]
        );
        assert_eq!(s.wpis_wywolania.len(), 1);
        assert_eq!(s.wpis_wywolania[0].0, d);
        assert_eq!(s.wpis_wywolania[0].1, Some(lista));
    }

    #[test]
    fn wpis_local_ai_bez_ustawienia_domyslny() {
        let mut s = SasiadTestowy::nowy();
        s.nazwa = "Inna nazwa".to_owned();
        s.adres = "http://127.0.0.1:9000/v1".to_owned();
        for d in [json!({}), Value::Null] {
            let w = wpis_local_ai(&mut s, &d, None).unwrap();
            assert_eq!(w["name"], json!("Inna nazwa"));
            assert_eq!(w["base_url"], json!("http://127.0.0.1:9000/v1"));
            assert_eq!(w["api_mode"], json!("chat_completions"));
            assert_eq!(w["discover_models"], json!(true));
            assert_eq!(w["enabled"], json!(false));
            assert_eq!(w["extra_body"]["max_tokens"], json!(1024));
        }
        assert!(s.wpis_wywolania.is_empty());
    }

    #[test]
    fn konfig_dict_pelna_struktura_i_limit_wtyczki() {
        let k = Katalog::nowy();
        let u = uklad(k.sciezka());
        let mut s = SasiadTestowy::nowy();
        let d = json!({"wlaczony": true, "nazwa": "Local AI", "adres": "http://127.0.0.1:8080/v1"});
        let lista = json!({"qwen3-1-7b": {"context_length": 65536}});
        let cfg = konfig_dict(&mut s, &u, Some(&d), Some(&lista)).unwrap();
        assert_eq!(
            cfg["model"],
            json!({"provider": "local-ai", "default": "qwen3-1-7b"})
        );
        assert_eq!(
            cfg["providers"]["local-ai"]["extra_body"]["max_tokens"],
            json!(1024)
        );
        assert_eq!(cfg["platform_toolsets"]["api_server"], json!([]));
        assert_eq!(
            cfg["memory"],
            json!({"memory_enabled": false, "user_profile_enabled": false})
        );
        assert!(cfg["memory"].get("provider").is_none());
        assert_eq!(
            cfg["plugins"],
            json!({"enabled": ["jarvo-styl"], "load_timeout_seconds": CZAS_LADOWANIA_WTYCZKI_S})
        );
        assert_eq!(cfg["agent"]["reasoning_effort"], json!("none"));
        assert_eq!(cfg["agent"]["max_turns"], json!(4));
        assert_eq!(cfg["agent"]["environment_probe"], json!(false));
        assert_eq!(cfg["agent"]["bot_mode_protocol"], json!(false));
        assert_eq!(
            cfg["platform_hints"]["api_server"]["replace"],
            json!(WSKAZOWKA_PLATFORMY)
        );
        assert_eq!(cfg["terminal"]["backend"], json!("local"));
        assert_eq!(cfg["terminal"]["cwd"], json!(as_posix(&katalog(&u))));
        assert_eq!(
            cfg["security"],
            json!({"protected_instruction_files": false})
        );
        assert_eq!(cfg["updates"], json!({"check": false}));
        let klucze: Vec<&str> = cfg
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            klucze,
            vec![
                "model",
                "providers",
                "agent",
                "memory",
                "skills",
                "platform_toolsets",
                "platform_hints",
                "terminal",
                "security",
                "updates",
                "plugins",
            ]
        );
        assert_eq!(s.model_wywolania[0].1, Some(lista.clone()));
        assert_eq!(s.wpis_wywolania[0].1, Some(lista));
    }

    #[test]
    fn konfig_dict_ustawienie_z_local_ai_i_domyslny_model() {
        let k = Katalog::nowy();
        let u = uklad(k.sciezka());
        let mut s = SasiadTestowy::nowy();
        s.ustawienie = json!({"wlaczony": true});
        s.model = json!("");
        let cfg = konfig_dict(&mut s, &u, None, None).unwrap();
        assert_eq!(s.ustawienia_ai, 1);
        assert_eq!(cfg["model"]["default"], json!("local-model"));
        assert_eq!(s.model_wywolania[0].0, json!({"wlaczony": true}));
        assert_eq!(s.model_wywolania[0].1, None);
        assert_eq!(s.wpis_wywolania[0].1, Some(json!({})));
    }

    #[test]
    fn konfig_dict_wylaczony_i_lista_nie_slownik() {
        let k = Katalog::nowy();
        let u = uklad(k.sciezka());
        let mut s = SasiadTestowy::nowy();
        s.ustawienie = json!({"wlaczony": false});
        let _ = konfig_dict(&mut s, &u, None, None).unwrap();
        assert_eq!(s.model_wywolania[0].1, Some(json!({})));
        assert_eq!(s.wpis_wywolania[0].1, Some(json!({})));
        let d = json!({"wlaczony": true});
        let lista = json!(["nie", "slownik"]);
        let _ = konfig_dict(&mut s, &u, Some(&d), Some(&lista)).unwrap();
        assert_eq!(s.model_wywolania[1].1, None);
        assert_eq!(s.wpis_wywolania[1].1, Some(json!({})));
    }

    #[test]
    fn konfig_yaml_naglowek_i_tresc() {
        let k = Katalog::nowy();
        let u = uklad(k.sciezka());
        let mut s = SasiadTestowy::nowy();
        let d = json!({"wlaczony": true});
        let lista = json!({"qwen3-1-7b": {"context_length": 65536}});
        let yaml = konfig_yaml(&mut s, &u, Some(&d), Some(&lista)).unwrap();
        let oczekiwany = format!(
            "# Profil pomocniczy trybu lekkiego (jarvo/lekki_profil.py): nie jest agentem floty.\n\
             # Krótka instrukcja, zero narzędzi, bez pamięci i skilli, wyłączone myślenie i limit max_tokens.\n\
             model:\n\
             \x20 provider: \"local-ai\"\n\
             \x20 default: \"qwen3-1-7b\"\n\
             providers:\n\
             \x20 local-ai:\n\
             \x20   name: \"Local AI\"\n\
             \x20   base_url: \"http://127.0.0.1:18080/v1\"\n\
             \x20   api_mode: \"chat_completions\"\n\
             \x20   discover_models: true\n\
             \x20   enabled: true\n\
             \x20   extra_body:\n\
             \x20     max_tokens: 1024\n\
             \x20     chat_template_kwargs:\n\
             \x20       enable_thinking: false\n\
             \x20     reasoning_budget: 0\n\
             agent:\n\
             \x20 reasoning_effort: \"none\"\n\
             \x20 max_turns: 4\n\
             \x20 execution_guidance: false\n\
             \x20 task_completion_guidance: false\n\
             \x20 parallel_tool_call_guidance: false\n\
             \x20 tool_use_enforcement: false\n\
             \x20 environment_probe: false\n\
             \x20 bot_mode_protocol: false\n\
             \x20 stall_guards: false\n\
             memory:\n\
             \x20 memory_enabled: false\n\
             \x20 user_profile_enabled: false\n\
             skills:\n\
             \x20 creation_nudge_interval: 0\n\
             platform_toolsets:\n\
             \x20 api_server: []\n\
             platform_hints:\n\
             \x20 api_server:\n\
             \x20   replace: \"{}\"\n\
             terminal:\n\
             \x20 backend: \"local\"\n\
             \x20 cwd: \"{}\"\n\
             security:\n\
             \x20 protected_instruction_files: false\n\
             updates:\n\
             \x20 check: false\n\
             plugins:\n\
             \x20 enabled:\n\
             \x20   - \"jarvo-styl\"\n\
             \x20 load_timeout_seconds: 120\n",
            WSKAZOWKA_PLATFORMY,
            as_posix(&katalog(&u)),
        );
        assert_eq!(yaml, oczekiwany);
    }

    #[test]
    fn yaml_skalar_klucz_i_linie() {
        assert_eq!(yaml_skalar(&Value::Null), "null");
        assert_eq!(yaml_skalar(&Value::Bool(true)), "true");
        assert_eq!(yaml_skalar(&Value::Bool(false)), "false");
        assert_eq!(yaml_skalar(&json!(1024)), "1024");
        assert_eq!(yaml_skalar(&json!(3.0)), "3.0");
        assert_eq!(yaml_skalar(&napis("abc")), "\"abc\"");
        assert_eq!(yaml_skalar(&napis("a\"b")), "\"a\\\"b\"");
        assert_eq!(yaml_skalar(&napis("a\\b")), "\"a\\\\b\"");
        assert_eq!(yaml_skalar(&napis("a\nb")), "\"a\\nb\"");
        assert_eq!(yaml_skalar(&napis("\u{1}")), "\"\\u0001\"");
        assert_eq!(yaml_skalar(&napis("ą")), "\"ą\"");
        assert_eq!(yaml_skalar(&json!([])), "\"[]\"");
        assert_eq!(yaml_skalar(&json!({})), "\"{}\"");

        assert_eq!(yaml_klucz("model"), "model");
        assert_eq!(yaml_klucz("a.b-c_1"), "a.b-c_1");
        assert_eq!(yaml_klucz("a b"), "\"a b\"");
        assert_eq!(yaml_klucz(""), "\"\"");
        assert_eq!(yaml_klucz("ą"), "\"ą\"");

        let w = slownik(vec![
            ("pusty_slownik", slownik(Vec::new())),
            ("pusta_lista", Value::Array(Vec::new())),
            (
                "lista",
                Value::Array(vec![napis("x"), Value::Bool(true)]),
            ),
            ("zagniezdzony", slownik(vec![("klucz", json!(1))])),
            (
                "lista_slownikow",
                Value::Array(vec![slownik(vec![("a", json!(1))])]),
            ),
        ]);
        assert_eq!(
            yaml_linie(&w, 0),
            vec![
                "pusty_slownik: {}",
                "pusta_lista: []",
                "lista:",
                "  - \"x\"",
                "  - true",
                "zagniezdzony:",
                "  klucz: 1",
                "lista_slownikow:",
                "  -",
                "    a: 1",
            ]
        );
        assert_eq!(yaml_linie(&slownik(Vec::new()), 2), vec!["    {}"]);
        assert_eq!(yaml_linie(&json!([]), 1), vec!["  []"]);
        assert_eq!(yaml_linie(&napis("x"), 1), vec!["  \"x\""]);
        assert_eq!(
            yaml_linie(&json!([{}, []]), 0),
            vec!["- \"{}\"", "- \"[]\""]
        );
    }

    #[test]
    fn zapisz_jesli_inny_idempotencja_i_uprawnienia() {
        let k = Katalog::nowy();
        let plik = k.sciezka().join("a").join("b").join("plik.txt");
        assert!(zapisz_jesli_inny(&plik, "abc\n", false).unwrap());
        assert_eq!(fs::read_to_string(&plik).unwrap(), "abc\n");
        assert!(!zapisz_jesli_inny(&plik, "abc\n", false).unwrap());
        assert!(zapisz_jesli_inny(&plik, "inna\n", false).unwrap());
        assert_eq!(fs::read_to_string(&plik).unwrap(), "inna\n");

        assert!(zapisz_jesli_inny(&plik, "0600\n", true).unwrap());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&plik).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }

        let zly = k.sciezka().join("zly.txt");
        fs::write(&zly, [0xffu8]).unwrap();
        let wynik = zapisz_jesli_inny(&zly, "abc\n", false);
        assert!(matches!(wynik, Err(Blad::Utf8 { .. })));
        assert_eq!(fs::read(&zly).unwrap(), vec![0xff]);
    }

    #[test]
    fn zapisz_jesli_inny_blad_katalogu_posredniego() {
        let k = Katalog::nowy();
        let plik_rodzica = k.sciezka().join("a");
        fs::write(&plik_rodzica, "x").unwrap();
        let plik = plik_rodzica.join("b").join("c.txt");
        let wynik = zapisz_jesli_inny(&plik, "abc\n", false);
        match wynik {
            Err(Blad::System { sciezka, .. }) => {
                #[cfg(unix)]
                assert_eq!(sciezka, Some(plik_rodzica.join("b")));
                #[cfg(windows)]
                assert_eq!(sciezka, Some(plik_rodzica));
            }
            inne => panic!("oczekiwano błędu systemu: {inne:?}"),
        }
    }

    #[test]
    fn zapewnij_env_dodaje_i_chroni_klucze() {
        let k = Katalog::nowy();
        let u = uklad(k.sciezka());
        let kat = katalog(&u);
        fs::create_dir_all(&kat).unwrap();
        fs::create_dir_all(&u.dane).unwrap();
        let mut s = SasiadTestowy::nowy();
        let d = json!({"wlaczony": true, "z_kluczem": true});
        fs::write(
            u.dane.join(".env"),
            "LOCAL_AI_API_KEY=tajny-klucz-123456\n",
        )
        .unwrap();
        assert!(zapewnij_env(&mut s, &u, &kat, &d).unwrap());
        let env = fs::read_to_string(kat.join(".env")).unwrap();
        assert_eq!(
            env,
            format!(
                "API_SERVER_KEY={}\nLOCAL_AI_API_KEY=tajny-klucz-123456\n",
                s.token
            )
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(kat.join(".env"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        assert!(!zapewnij_env(&mut s, &u, &kat, &d).unwrap());
        assert_eq!(s.tokeny, 1);

        fs::write(u.dane.join(".env"), "LOCAL_AI_API_KEY=nowy-klucz\n").unwrap();
        assert!(zapewnij_env(&mut s, &u, &kat, &d).unwrap());
        let env = fs::read_to_string(kat.join(".env")).unwrap();
        assert!(env.contains("API_SERVER_KEY="));
        assert_eq!(env.matches("LOCAL_AI_API_KEY=").count(), 1);
        assert!(env.contains("LOCAL_AI_API_KEY=nowy-klucz\n"));
    }

    #[test]
    fn zapewnij_env_krotki_klucz_i_bledy() {
        let k = Katalog::nowy();
        let u = uklad(k.sciezka());
        let kat = katalog(&u);
        fs::create_dir_all(&kat).unwrap();
        fs::create_dir_all(&u.dane).unwrap();
        let mut s = SasiadTestowy::nowy();
        let d = json!({"wlaczony": true, "z_kluczem": true});

        fs::write(kat.join(".env"), "API_SERVER_KEY=short").unwrap();
        assert!(zapewnij_env(&mut s, &u, &kat, &d).unwrap());
        let env = fs::read_to_string(kat.join(".env")).unwrap();
        assert!(env.starts_with("API_SERVER_KEY=short\nAPI_SERVER_KEY="));
        assert!(!env.contains("LOCAL_AI_API_KEY"));

        fs::write(kat.join(".env"), "API_SERVER_KEY=abcdefghijklmnop").unwrap();
        let bez_klucza = json!({});
        assert!(!zapewnij_env(&mut s, &u, &kat, &bez_klucza).unwrap());
        assert_eq!(
            fs::read_to_string(kat.join(".env")).unwrap(),
            "API_SERVER_KEY=abcdefghijklmnop"
        );

        fs::write(u.dane.join(".env"), "LOCAL_AI_API_KEY=\n").unwrap();
        fs::write(
            kat.join(".env"),
            "API_SERVER_KEY=abcdefghijklmnop\n",
        )
        .unwrap();
        assert!(!zapewnij_env(&mut s, &u, &kat, &d).unwrap());
        assert!(
            !fs::read_to_string(kat.join(".env"))
                .unwrap()
                .contains("LOCAL_AI_API_KEY")
        );

        fs::write(u.dane.join(".env"), [0xffu8]).unwrap();
        let wynik = zapewnij_env(&mut s, &u, &kat, &d);
        assert!(matches!(wynik, Err(Blad::Utf8 { .. })));
    }

    #[test]
    fn zapewnij_tworzy_profil_idempotentnie_i_sprzata_dowiazania() {
        let k = Katalog::nowy();
        let u = uklad(k.sciezka());
        fs::create_dir_all(u.dane.join("plugins").join("jarvo-styl")).unwrap();
        fs::create_dir_all(&u.stan).unwrap();
        fs::write(
            u.dane.join(".env"),
            "LOCAL_AI_API_KEY=tajny-klucz-123456\n",
        )
        .unwrap();
        let mut s = SasiadTestowy::nowy();
        s.wpis = json!({
            "name": "Local AI",
            "base_url": "http://127.0.0.1:8080/v1",
            "api_mode": "chat_completions",
            "discover_models": true,
            "enabled": true,
            "key_env": "LOCAL_AI_API_KEY",
            "models": {"qwen3-1-7b": {"context_length": 65536}},
        });
        s.model = json!("qwen3-1-7b");
        let d = json!({
            "wlaczony": true,
            "nazwa": "Local AI",
            "adres": "http://127.0.0.1:8080/v1",
            "z_kluczem": true,
        });
        let lista = json!({"qwen3-1-7b": {"context_length": 65536}});

        let w1 = zapewnij(&mut s, &u, Some(&d), Some(&lista)).unwrap();
        let kat = katalog(&u);
        assert_eq!(w1["profil"], json!(PROFIL));
        assert_eq!(w1["katalog"], json!(kat.to_string_lossy().into_owned()));
        assert_eq!(w1["utworzony"], json!(true));
        assert_eq!(w1["zmieniony"], json!(true));
        assert_eq!(fs::read_to_string(kat.join("SOUL.md")).unwrap(), SOUL);
        let cfg = fs::read_to_string(kat.join("config.yaml")).unwrap();
        assert!(cfg.contains("provider: \"local-ai\""));
        assert!(cfg.contains("default: \"qwen3-1-7b\""));
        assert!(cfg.contains("max_tokens: 1024"));
        assert!(cfg.contains("enable_thinking: false"));
        assert!(cfg.contains("reasoning_budget: 0"));
        assert!(cfg.contains("load_timeout_seconds: 120"));
        let env = fs::read_to_string(kat.join(".env")).unwrap();
        assert!(env.contains("API_SERVER_KEY="));
        assert!(env.contains("LOCAL_AI_API_KEY=tajny-klucz-123456"));
        let klucz1 = env
            .lines()
            .find(|l| l.starts_with("API_SERVER_KEY="))
            .unwrap()
            .to_owned();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(kat.join(".env"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        let link = kat.join("plugins").join(WTYCZKA_STYLU);
        let wtyczka = u.dane.join("plugins").join(WTYCZKA_STYLU);
        assert!(przenosne_rdzen::jest_dowiazaniem(&link));
        assert_eq!(
            fs::canonicalize(&link).unwrap(),
            fs::canonicalize(&wtyczka).unwrap()
        );

        let tokeny_przed = s.tokeny;
        let w2 = zapewnij(&mut s, &u, Some(&d), Some(&lista)).unwrap();
        assert_eq!(w2["utworzony"], json!(false));
        assert_eq!(w2["zmieniony"], json!(false));
        assert_eq!(s.tokeny, tokeny_przed);
        assert!(
            fs::read_to_string(kat.join(".env"))
                .unwrap()
                .contains(&klucz1)
        );

        let cel_wiedza = u.dane.join("plugins").join("jarvo-wiedza");
        fs::create_dir_all(&cel_wiedza).unwrap();
        let stary = kat.join("plugins").join("jarvo-wiedza");
        przenosne_rdzen::ustaw_dowiazanie(&stary, &cel_wiedza).unwrap();
        let w3 = zapewnij(&mut s, &u, Some(&d), Some(&lista)).unwrap();
        assert_eq!(w3["zmieniony"], json!(true));
        assert!(!przenosne_rdzen::jest_dowiazaniem(&stary));
        assert!(cel_wiedza.is_dir());
        let mut nazwy: Vec<String> = fs::read_dir(kat.join("plugins"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        nazwy.sort();
        assert_eq!(nazwy, vec![WTYCZKA_STYLU.to_owned()]);
    }

    #[test]
    fn zapewnij_bez_wtyczki_i_z_ustawieniem_local_ai() {
        let k = Katalog::nowy();
        let u = uklad(k.sciezka());
        fs::create_dir_all(&u.dane).unwrap();
        let kat = katalog(&u);
        fs::create_dir_all(&kat).unwrap();
        fs::write(kat.join("config.yaml"), "stara tresc\n").unwrap();
        let mut s = SasiadTestowy::nowy();
        s.ustawienie = json!({"wlaczony": false});
        let w = zapewnij(&mut s, &u, None, None).unwrap();
        assert_eq!(s.ustawienia_ai, 1);
        assert_eq!(w["utworzony"], json!(false));
        assert_eq!(w["zmieniony"], json!(true));
        assert!(!kat.join("plugins").exists());
        assert_eq!(fs::read_to_string(kat.join("SOUL.md")).unwrap(), SOUL);
        assert_ne!(
            fs::read_to_string(kat.join("config.yaml")).unwrap(),
            "stara tresc\n"
        );
        assert_eq!(s.model_wywolania[0].1, Some(json!({})));
        assert_eq!(s.wpis_wywolania[0].1, Some(json!({})));
    }

    #[test]
    fn zapewnij_ignoruje_blad_dowiazania_wtyczki() {
        let k = Katalog::nowy();
        let u = uklad(k.sciezka());
        fs::create_dir_all(u.dane.join("plugins").join(WTYCZKA_STYLU)).unwrap();
        let kat = katalog(&u);
        fs::create_dir_all(kat.join("plugins").join(WTYCZKA_STYLU)).unwrap();
        let mut s = SasiadTestowy::nowy();
        let d = json!({"wlaczony": true});
        let w = zapewnij(&mut s, &u, Some(&d), Some(&json!({}))).unwrap();
        assert_eq!(w["zmieniony"], json!(true));
        assert!(kat.join("plugins").join(WTYCZKA_STYLU).is_dir());
        assert!(
            !przenosne_rdzen::jest_dowiazaniem(&kat.join("plugins").join(WTYCZKA_STYLU))
        );
    }
}
