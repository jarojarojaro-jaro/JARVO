//! Wtyczka jarvo-przegladarka w Ruście: zakładanie nowych kont agenta z hasłem z sejfu Hermesa
//! (`komputer/przegladarka_plugin/__init__.py`, wyrocznia c69cbc2b).
//!
//! Tryb `jarvo-komputer przegladarka-plugin` (`crate::przegladarka_plugin::main() -> i32`): cienki styk Pythona
//! uruchamia program i rozmawia z nim prywatnym potokiem JSON Lines. Decyzje (walidacja, typ identyfikatora, hasło,
//! kolejność wywołań, obsługa błędów i wynik) podejmuje Rust; do Pythona idą wyłącznie wywołania zaufanych funkcji
//! Hermesa (sejf, klasyfikator pól, redakcja, kanał browser_vault). Hasło nigdy nie trafia do argumentów CLI,
//! odpowiedzi narzędzia ani dziennika.

use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::sync::LazyLock;

use jarvo_rdzen::fundament::json::{
    dumps, dumps_zwiezly, parsuj, prawdziwa, tekst_pythona, typ_pythona, wartosc_cyfry,
};
use jarvo_rdzen::system::{py_strip, repr_napisu};
use regex::Regex;
use serde_json::{json, Map, Value};

pub(crate) const NOWE_KONTO: &str = "browser_vault_new_login";
pub(crate) const DLUGOSC: i64 = 24;
pub(crate) const DLUGOSC_MIN: i64 = 12;
pub(crate) const DLUGOSC_MAX: i64 = 64;
pub(crate) const SYMBOLE: &str = "-_.!@#%+=";
pub(crate) const DALEJ: &str = "Wpisz identyfikator w pole e-mail albo loginu przez browser_exec, dokończ formularz i wyślij go; później logujesz się na to konto przez browser_vault (action=\"fill\") z tym uchwytem.";

static RE_TELEFON: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A(?:\(\s*)?\+?[\d\s().-]+\z").expect("wzór telefonu"));

pub(crate) fn schemat_nowe_konto() -> Value {
    json!({
        "name": NOWE_KONTO,
        "description": "Zakłada NOWE konto agenta na otwartej stronie rejestracji: tworzy silne hasło, zapisuje je w sejfie Hermesa dla originu tej strony i wpisuje je w każde widoczne pole hasła (hasło i powtórzenie), a Ty dostajesz tylko uchwyt sejfu i liczbę wypełnionych pól. Hasła nigdy nie wymyślasz, nie wpisujesz sam, nie zapisujesz w plikach ani nie podajesz w rozmowie; identyfikator (e-mail albo login konta agenta) wpisujesz sam przez browser_exec. Do istniejącego konta służy browser_vault (action=\"list\" i action=\"fill\").",
        "parameters": {
            "type": "object",
            "properties": {
                "identifier": {"type": "string", "description": "E-mail albo login konta agenta, którym rejestrujesz konto."},
                "label": {"type": "string", "description": "Krótka nazwa serwisu dla wpisu w sejfie (domyślnie host strony)."},
                "dlugosc": {"type": "integer", "minimum": DLUGOSC_MIN, "maximum": DLUGOSC_MAX,
                            "description": format!("Długość hasła, domyślnie {DLUGOSC}; mniej tylko, gdy strona ma limit.")},
                "znaki": {"type": "boolean",
                          "description": "Czy hasło ma symbole (domyślnie tak: litery, cyfry i kilka bezpiecznych symboli); false, gdy strona przyjmuje tylko litery i cyfry."},
            },
            "required": ["identifier"],
        },
    })
}

fn losowy_indeks(n: usize) -> Option<usize> {
    if n <= 1 {
        return Some(0);
    }
    let n32 = u32::try_from(n).ok()?;
    let prog = u32::MAX - (u32::MAX % n32);
    loop {
        let mut bajty = [0u8; 4];
        getrandom::getrandom(&mut bajty).ok()?;
        let x = u32::from_le_bytes(bajty);
        if x < prog {
            return Some((x % n32) as usize);
        }
    }
}

fn token_hex(ile: usize) -> Option<String> {
    let mut bajty = vec![0u8; ile];
    getrandom::getrandom(&mut bajty).ok()?;
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut wynik = String::with_capacity(ile * 2);
    for b in bajty {
        wynik.push(HEX[(b >> 4) as usize] as char);
        wynik.push(HEX[(b & 0x0f) as usize] as char);
    }
    Some(wynik)
}

/// Hasło jak `secrets.choice`: małe i wielkie litery, cyfry i (przy `znaki`) symbole z `SYMBOLE`,
/// każda grupa co najmniej raz; długość przycięta do `DLUGOSC_MIN..=DLUGOSC_MAX`.
fn nowe_haslo(dlugosc: i128, znaki: bool) -> Option<String> {
    let dlugosc = dlugosc.clamp(i128::from(DLUGOSC_MIN), i128::from(DLUGOSC_MAX)) as usize;
    let mut grupy: Vec<&str> = vec![
        "abcdefghijklmnopqrstuvwxyz",
        "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        "0123456789",
    ];
    if znaki {
        grupy.push(SYMBOLE);
    }
    let alfabet: Vec<char> = grupy.iter().flat_map(|g| g.chars()).collect();
    let grupy_znaki: Vec<Vec<char>> = grupy.iter().map(|g| g.chars().collect()).collect();
    loop {
        let mut haslo = String::with_capacity(dlugosc);
        for _ in 0..dlugosc {
            let i = losowy_indeks(alfabet.len())?;
            haslo.push(alfabet[i]);
        }
        if grupy_znaki
            .iter()
            .all(|grupa| haslo.chars().any(|z| grupa.contains(&z)))
        {
            return Some(haslo);
        }
    }
}

fn blad_wywolania(typ: &str, tekst: impl Into<String>) -> BladWywolania {
    BladWywolania {
        typ: typ.to_owned(),
        tekst: tekst.into(),
        id_bledu: None,
    }
}

fn int_ze_stringa(s: &str) -> Result<i128, BladWywolania> {
    if let Some(n) = parsuj::<i128>(s) {
        return Ok(n);
    }
    let t = py_strip(s);
    let mut iter = t.chars().peekable();
    let mut ujemna = false;
    if let Some(&z) = iter.peek() {
        if z == '+' || z == '-' {
            ujemna = z == '-';
            iter.next();
        }
    }
    let mut cyfry = 0usize;
    let mut poprzednia_cyfra = false;
    let mut poprawna = true;
    for z in iter {
        if wartosc_cyfry(z).is_some() {
            cyfry += 1;
            poprzednia_cyfra = true;
        } else if z == '_' {
            if !poprzednia_cyfra {
                poprawna = false;
                break;
            }
            poprzednia_cyfra = false;
        } else {
            poprawna = false;
            break;
        }
    }
    if poprawna && cyfry > 0 && poprzednia_cyfra {
        return Ok(if ujemna { i128::MIN } else { i128::MAX });
    }
    Err(blad_wywolania(
        "ValueError",
        format!("invalid literal for int() with base 10: {}", repr_napisu(s)),
    ))
}

fn int_z_wartosci(v: &Value) -> Result<i128, BladWywolania> {
    match v {
        Value::Bool(b) => Ok(i128::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i128::from(i))
            } else if let Some(u) = n.as_u64() {
                Ok(i128::from(u))
            } else if let Some(f) = n.as_f64() {
                if f.is_nan() {
                    Err(blad_wywolania(
                        "ValueError",
                        "cannot convert float NaN to integer",
                    ))
                } else if f.is_infinite() {
                    Err(blad_wywolania(
                        "OverflowError",
                        "cannot convert float infinity to integer",
                    ))
                } else if f >= i128::MAX as f64 {
                    Ok(i128::MAX)
                } else if f <= i128::MIN as f64 {
                    Ok(i128::MIN)
                } else {
                    Ok(f.trunc() as i128)
                }
            } else {
                Err(blad_wywolania("TypeError", "nieprawidłowa liczba"))
            }
        }
        Value::String(s) => int_ze_stringa(s),
        inne => Err(blad_wywolania(
            "TypeError",
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                typ_pythona(inne)
            ),
        )),
    }
}

fn nowe_haslo_z_wartosci(dlugosc: &Value, znaki: &Value) -> Result<String, BladWywolania> {
    let dlugosc = int_z_wartosci(dlugosc)?;
    nowe_haslo(dlugosc, prawdziwa(znaki)).ok_or_else(|| {
        blad_wywolania("OSError", "brak losowości systemowej")
    })
}

fn typ_identyfikatora(identyfikator: &str) -> &'static str {
    if identyfikator.contains('@') {
        return "email";
    }
    if RE_TELEFON.is_match(identyfikator)
        && identyfikator
            .chars()
            .filter(|z| wartosc_cyfry(*z).is_some())
            .count()
            >= 7
    {
        return "phone";
    }
    "username"
}

fn blad_json(rodzaj: &str, tekst: &str) -> String {
    let mut mapa = Map::new();
    mapa.insert("success".to_owned(), Value::Bool(false));
    mapa.insert("error_type".to_owned(), Value::String(rodzaj.to_owned()));
    mapa.insert("error".to_owned(), Value::String(tekst.to_owned()));
    dumps(&Value::Object(mapa), false, false, None)
}

fn liczba_z_i128(n: i128) -> Value {
    if let Ok(i) = i64::try_from(n) {
        Value::from(i)
    } else if let Ok(u) = u64::try_from(n) {
        Value::from(u)
    } else if n > 0 {
        Value::from(i64::MAX)
    } else {
        Value::from(i64::MIN)
    }
}

fn tekst_albo(v: Option<&Value>, domyslny: &str) -> String {
    match v {
        Some(val) if prawdziwa(val) => tekst_pythona(val),
        _ => domyslny.to_owned(),
    }
}

struct BladWywolania {
    typ: String,
    tekst: String,
    id_bledu: Option<u64>,
}

enum Blad {
    Wywolanie(BladWywolania),
    Protokol(String),
}

struct Protokol {
    wejscie: BufReader<io::Stdin>,
    wyjscie: BufWriter<io::Stdout>,
    nastepny_id: u64,
}

impl Protokol {
    fn nowy(wejscie: BufReader<io::Stdin>, wyjscie: BufWriter<io::Stdout>) -> Self {
        Self {
            wejscie,
            wyjscie,
            nastepny_id: 1,
        }
    }

    fn wyslij(&mut self, wartosc: &Value) -> Result<(), Blad> {
        let tekst = dumps_zwiezly(wartosc);
        self.wyjscie
            .write_all(tekst.as_bytes())
            .and_then(|()| self.wyjscie.write_all(b"\n"))
            .and_then(|()| self.wyjscie.flush())
            .map_err(|e| Blad::Protokol(format!("zapis do potoku: {e}")))
    }

    fn zapytaj(&mut self, op: &str, args: Vec<Value>) -> Result<Value, Blad> {
        let id = self.nastepny_id;
        self.nastepny_id = self.nastepny_id.wrapping_add(1);
        let mut zadanie = Map::new();
        zadanie.insert("id".to_owned(), Value::from(id));
        zadanie.insert("op".to_owned(), Value::String(op.to_owned()));
        zadanie.insert("args".to_owned(), Value::Array(args));
        self.wyslij(&Value::Object(zadanie))?;
        let mut linia = String::new();
        let n = self
            .wejscie
            .read_line(&mut linia)
            .map_err(|e| Blad::Protokol(format!("odczyt z potoku: {e}")))?;
        if n == 0 {
            return Err(Blad::Protokol("koniec potoku".to_owned()));
        }
        let oczyszczona = linia.trim_end_matches(&['\r', '\n'][..]);
        let odp: Value = serde_json::from_str(oczyszczona)
            .map_err(|e| Blad::Protokol(format!("zły JSON odpowiedzi: {e}")))?;
        let Some(mapa) = odp.as_object() else {
            return Err(Blad::Protokol("odpowiedź nie jest obiektem".to_owned()));
        };
        if mapa.get("id").and_then(Value::as_u64) != Some(id) {
            return Err(Blad::Protokol("niezgodny identyfikator odpowiedzi".to_owned()));
        }
        if let Some(wynik) = mapa.get("wynik") {
            return Ok(wynik.clone());
        }
        if let Some(blad) = mapa.get("blad").and_then(Value::as_object) {
            let typ = blad
                .get("typ")
                .and_then(Value::as_str)
                .unwrap_or("Exception")
                .to_owned();
            let tekst = blad
                .get("tekst")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let id_bledu = blad.get("id").and_then(Value::as_u64);
            return Err(Blad::Wywolanie(BladWywolania {
                typ,
                tekst,
                id_bledu,
            }));
        }
        Err(Blad::Protokol(
            "odpowiedź bez wyniku i błędu".to_owned(),
        ))
    }

    fn zakoncz(&mut self, mapa: Map<String, Value>) {
        let _ = self.wyslij(&Value::Object(mapa));
    }
}

fn wyslij_wynik(prot: &mut Protokol, tekst: &str) {
    let mut mapa = Map::new();
    mapa.insert("typ".to_owned(), Value::String("wynik".to_owned()));
    mapa.insert("tekst".to_owned(), Value::String(tekst.to_owned()));
    prot.zakoncz(mapa);
}

fn wyslij_blad(prot: &mut Protokol, typ: &str, tekst: &str) {
    let mut mapa = Map::new();
    mapa.insert("typ".to_owned(), Value::String("blad".to_owned()));
    mapa.insert("typ_bledu".to_owned(), Value::String(typ.to_owned()));
    mapa.insert("tekst".to_owned(), Value::String(tekst.to_owned()));
    prot.zakoncz(mapa);
}

fn wyslij_wyjatek(prot: &mut Protokol, blad: &BladWywolania) {
    let mut mapa = Map::new();
    mapa.insert("typ".to_owned(), Value::String("wyjatek".to_owned()));
    mapa.insert("typ_bledu".to_owned(), Value::String(blad.typ.clone()));
    mapa.insert("tekst".to_owned(), Value::String(blad.tekst.clone()));
    if let Some(id) = blad.id_bledu {
        mapa.insert("id_bledu".to_owned(), Value::from(id));
    }
    prot.zakoncz(mapa);
}

fn polacz_wyjscie<T>(glowny: Result<T, Blad>, wyjscie: Result<Value, Blad>) -> Result<T, Blad> {
    match wyjscie {
        Ok(_) => glowny,
        Err(e) => Err(e),
    }
}

fn brak_strony(prot: &mut Protokol, tid: &Value) -> Result<String, Blad> {
    let komunikat = "Najpierw otwórz stronę rejestracji serwisu przez browser_exec; hasło jest zapisywane dla jej originu.";
    let odp = prot.zapytaj(
        "unreadable_page_refusal",
        vec![tid.clone(), Value::String(komunikat.to_owned())],
    )?;
    if odp.get("ma").is_some_and(prawdziwa) {
        let odmowa = odp.get("wynik").cloned().unwrap_or(Value::Null);
        if let Some(mapa) = odmowa.as_object()
            && mapa.get("error_type").is_some_and(prawdziwa)
        {
            return Ok(dumps(&odmowa, false, false, None));
        }
    }
    Ok(blad_json("brak_strony", komunikat))
}

fn pola_hasla(prot: &mut Protokol, tid: &Value, nonce: &str) -> Result<Vec<Value>, Blad> {
    let js = prot.zapytaj(
        "build_inspection_js",
        vec![Value::String(nonce.to_owned())],
    )?;
    let inspekcja = prot.zapytaj("eval_js", vec![tid.clone(), js])?;
    let Some(mapa) = inspekcja.as_object() else {
        return Err(Blad::Wywolanie(blad_wywolania(
            "AttributeError",
            format!(
                "'{}' object has no attribute 'get'",
                typ_pythona(&inspekcja)
            ),
        )));
    };
    let surowe = if mapa.get("success").is_some_and(prawdziwa) {
        let raw = mapa.get("result").cloned().unwrap_or(Value::Null);
        prot.zapytaj("parse_json_result", vec![raw])?
    } else {
        Value::Null
    };
    let surowe = if surowe.is_string() {
        prot.zapytaj("parse_json_result", vec![surowe])?
    } else {
        surowe
    };
    let mut pola = Vec::new();
    if let Some(lista) = surowe.as_array() {
        for r in lista {
            if r.is_object() {
                let p = prot.zapytaj("login_control", vec![r.clone()])?;
                if p.get("type").and_then(Value::as_str) == Some("password") {
                    pola.push(p.get("index").cloned().unwrap_or(Value::Null));
                }
            }
        }
    }
    Ok(pola)
}

struct Etap {
    wynik: Value,
    odp: Option<Value>,
    odczyt: Option<Value>,
    wypelnione: i64,
}

impl Etap {
    fn nowy() -> Self {
        Self {
            wynik: json!({}),
            odp: None,
            odczyt: None,
            wypelnione: 0,
        }
    }

    fn blad(&mut self, e: BladWywolania) {
        self.wynik = json!({
            "success": false,
            "error": format!("{}: {}", e.typ, e.tekst),
        });
        self.odp = None;
        self.wypelnione = 0;
    }
}

fn krok(
    prot: &mut Protokol,
    op: &str,
    args: Vec<Value>,
    etap: &mut Etap,
) -> Result<Option<Value>, Blad> {
    match prot.zapytaj(op, args) {
        Ok(v) => Ok(Some(v)),
        Err(Blad::Wywolanie(e)) => {
            etap.blad(e);
            Ok(None)
        }
        Err(Blad::Protokol(p)) => Err(Blad::Protokol(p)),
    }
}

fn etap_wypelniania(
    prot: &mut Protokol,
    tid: &Value,
    nonce: &str,
    origin: &Value,
    haslo: &str,
    pola: &[Value],
) -> Result<Etap, Blad> {
    let mut etap = Etap::nowy();
    macro_rules! krok {
        ($op:expr, $args:expr) => {
            match krok(prot, $op, $args, &mut etap)? {
                Some(v) => v,
                None => return Ok(etap),
            }
        };
    }
    krok!("redact_register", vec![Value::String(haslo.to_owned())]);
    let wpisy: Vec<Value> = pola
        .iter()
        .map(|index| {
            let mut m = Map::new();
            m.insert("index".to_owned(), index.clone());
            m.insert(
                "token".to_owned(),
                Value::String("current-password".to_owned()),
            );
            m.insert("value".to_owned(), Value::String(haslo.to_owned()));
            Value::Object(m)
        })
        .collect();
    let wpisy_wart = Value::Array(wpisy);
    let js = krok!(
        "build_fill_js",
        vec![
            wpisy_wart.clone(),
            origin.clone(),
            Value::String(nonce.to_owned()),
        ]
    );
    let wynik_val = krok!("eval_js_secret", vec![tid.clone(), js]);
    let Some(m_wynik) = wynik_val.as_object() else {
        etap.blad(blad_wywolania(
            "AttributeError",
            format!(
                "'{}' object has no attribute 'get'",
                typ_pythona(&wynik_val)
            ),
        ));
        return Ok(etap);
    };
    let odp_val = if m_wynik.get("success").is_some_and(prawdziwa) {
        let raw = m_wynik.get("result").cloned().unwrap_or(Value::Null);
        let parsed = krok!("parse_json_result", vec![raw]);
        if parsed.is_string() {
            Some(krok!("parse_json_result", vec![parsed]))
        } else {
            Some(parsed)
        }
    } else {
        None
    };
    let wyp = match odp_val.as_ref().and_then(Value::as_object) {
        Some(mapa) => {
            let raw = mapa.get("filled").cloned().unwrap_or_else(|| json!(0));
            let raw = if prawdziwa(&raw) { raw } else { json!(0) };
            match int_z_wartosci(&raw) {
                Ok(n) => i64::try_from(n).unwrap_or(if n < 0 { i64::MIN } else { i64::MAX }),
                Err(e) => {
                    etap.blad(e);
                    return Ok(etap);
                }
            }
        }
        None => 0,
    };
    let mut wypelnione = wyp;
    if wypelnione != 0 {
        let rb = krok!(
            "read_back",
            vec![
                tid.clone(),
                wpisy_wart,
                Value::String(nonce.to_owned()),
                origin.clone(),
            ]
        );
        if rb.get("ma").is_some_and(prawdziwa) {
            let odczyt_val = rb.get("wynik").cloned().unwrap_or(Value::Null);
            etap.odczyt = Some(odczyt_val.clone());
            let Some(m_odczyt) = odczyt_val.as_object() else {
                etap.blad(blad_wywolania(
                    "AttributeError",
                    format!(
                        "'{}' object has no attribute 'get'",
                        typ_pythona(&odczyt_val)
                    ),
                ));
                return Ok(etap);
            };
            if !m_odczyt.get("success").is_some_and(prawdziwa) {
                wypelnione = 0;
            }
        }
    }
    etap.wynik = wynik_val;
    etap.odp = odp_val;
    etap.wypelnione = wypelnione;
    Ok(etap)
}

fn blad_zapisu(
    prot: &mut Protokol,
    e: &BladWywolania,
    sekret: &Value,
) -> Result<String, Blad> {
    let opis = format!("{}: {}", e.typ, e.tekst);
    let scrub = prot.zapytaj(
        "scrub_secret",
        vec![Value::String(opis), sekret.clone()],
    )?;
    let scrubbed = scrub
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| tekst_pythona(&scrub));
    let przyciety: String = scrubbed.chars().take(200).collect();
    Ok(blad_json(
        "sejf_niedostepny",
        &format!("Nie udało się zapisać hasła w sejfie Hermesa, więc niczego nie wpisano: {przyciety}"),
    ))
}

fn powod_bledu(
    prot: &mut Protokol,
    etap: &Etap,
    sekret: &Value,
) -> Result<(String, String), Blad> {
    if let Some(mapa) = etap.odp.as_ref().and_then(Value::as_object)
        && mapa
            .get("refused")
            .is_some_and(|v| v.as_str() == Some("origin_changed"))
    {
        return Ok((
            "strona zmieniła adres przed wpisem".to_owned(),
            "origin_changed".to_owned(),
        ));
    }
    if let Some(mapa) = etap.odczyt.as_ref().and_then(Value::as_object)
        && !mapa.get("success").is_some_and(prawdziwa)
    {
        let surowy = tekst_albo(mapa.get("error"), "strona odrzuciła wpisane hasło");
        let scrub = prot.zapytaj(
            "scrub_secret",
            vec![Value::String(surowy), sekret.clone()],
        )?;
        let scrubbed = scrub
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| tekst_pythona(&scrub));
        let powod: String = scrubbed.chars().take(200).collect();
        let rodzaj = tekst_albo(mapa.get("error_type"), "wpis_nieudany");
        return Ok((powod, rodzaj));
    }
    let mapa = etap.wynik.as_object();
    let surowy = tekst_albo(mapa.and_then(|m| m.get("error")), "żadne pole nie przyjęło hasła");
    let scrub = prot.zapytaj(
        "scrub_secret",
        vec![Value::String(surowy), sekret.clone()],
    )?;
    let scrubbed = scrub
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| tekst_pythona(&scrub));
    let powod: String = scrubbed.chars().take(200).collect();
    let rodzaj = tekst_albo(mapa.and_then(|m| m.get("error_type")), "wpis_nieudany");
    Ok((powod, rodzaj))
}

struct Zadanie {
    identyfikator: String,
    label: String,
    dlugosc: i128,
    znaki: bool,
    hook_haslo: bool,
}

fn wewnatrz_stempli(
    prot: &mut Protokol,
    tid: &Value,
    origin: &Value,
    nonce: &str,
    zadanie: &Zadanie,
) -> Result<String, Blad> {
    let pola = pola_hasla(prot, tid, nonce)?;
    if pola.is_empty() {
        let tekst = format!(
            "Na stronie {} nie ma widocznego pola hasła, więc niczego nie zapisano; przejdź do kroku formularza z hasłem i wywołaj narzędzie ponownie.",
            tekst_pythona(origin)
        );
        return Ok(blad_json("brak_pola_hasla", &tekst));
    }
    let haslo = if zadanie.hook_haslo {
        let haslo_val = prot.zapytaj(
            "nowe_haslo",
            vec![liczba_z_i128(zadanie.dlugosc), Value::Bool(zadanie.znaki)],
        )?;
        match haslo_val.as_str() {
            Some(s) => s.to_owned(),
            None => {
                return Err(Blad::Wywolanie(blad_wywolania(
                    "TypeError",
                    format!("nowe_haslo zwróciło {} zamiast tekstu", typ_pythona(&haslo_val)),
                )));
            }
        }
    } else {
        match nowe_haslo(zadanie.dlugosc, zadanie.znaki) {
            Some(haslo) => haslo,
            None => {
                return Err(Blad::Wywolanie(blad_wywolania(
                    "OSError",
                    "brak losowości systemowej",
                )));
            }
        }
    };
    let mut sekret = Map::new();
    sekret.insert("password".to_owned(), Value::String(haslo.clone()));
    let sekret_val = Value::Object(sekret);
    let mut wpis = Map::new();
    wpis.insert(
        "identifier_type".to_owned(),
        Value::String(typ_identyfikatora(&zadanie.identyfikator).to_owned()),
    );
    wpis.insert(
        "identifier".to_owned(),
        Value::String(zadanie.identyfikator.clone()),
    );
    wpis.insert("password".to_owned(), Value::String(haslo.clone()));
    let wpis_val = Value::Object(wpis);
    let origin_s = match origin.as_str() {
        Some(s) => s.to_owned(),
        None => {
            let e = blad_wywolania(
                "AttributeError",
                format!(
                    "'{}' object has no attribute 'split'",
                    typ_pythona(origin)
                ),
            );
            return blad_zapisu(prot, &e, &sekret_val);
        }
    };
    let host = origin_s
        .split_once("://")
        .map(|(_, reszta)| reszta)
        .unwrap_or(&origin_s);
    let etykieta_raw = py_strip(&zadanie.label);
    let etykieta = if etykieta_raw.is_empty() {
        host.to_owned()
    } else {
        etykieta_raw.to_owned()
    };
    let meta_id = match prot.zapytaj(
        "vault_add",
        vec![
            Value::String("login".to_owned()),
            Value::String(etykieta),
            wpis_val,
            origin.clone(),
        ],
    ) {
        Ok(v) => v,
        Err(Blad::Wywolanie(e)) => return blad_zapisu(prot, &e, &sekret_val),
        Err(Blad::Protokol(p)) => return Err(Blad::Protokol(p)),
    };
    let etap = etap_wypelniania(prot, tid, nonce, origin, &haslo, &pola)?;
    if etap.wypelnione == 0 {
        match prot.zapytaj("vault_remove", vec![meta_id.clone()]) {
            Ok(_) => {}
            Err(Blad::Wywolanie(e)) => {
                let tekst = format!(
                    "jarvo-przegladarka: nie usunięto wpisu {} po nieudanym wpisie hasła: {}",
                    tekst_pythona(&meta_id),
                    e.typ
                );
                let _ = prot.zapytaj("warning", vec![Value::String(tekst)]);
            }
            Err(Blad::Protokol(p)) => return Err(Blad::Protokol(p)),
        }
        let (powod, rodzaj) = powod_bledu(prot, &etap, &sekret_val)?;
        return Ok(blad_json(
            &rodzaj,
            &format!("Hasła nie wpisano w stronę ({powod}), więc wpis w sejfie usunięto i nic nie zostało zapisane."),
        ));
    }
    let mut wynik = Map::new();
    wynik.insert("success".to_owned(), Value::Bool(true));
    wynik.insert("handle".to_owned(), meta_id);
    wynik.insert("origin".to_owned(), origin.clone());
    wynik.insert(
        "identifier".to_owned(),
        Value::String(zadanie.identyfikator.clone()),
    );
    wynik.insert("wypelnione_pola".to_owned(), Value::from(etap.wypelnione));
    wynik.insert("next".to_owned(), Value::String(DALEJ.to_owned()));
    Ok(dumps(&Value::Object(wynik), false, false, None))
}

fn wewnatrz_przypiecia(
    prot: &mut Protokol,
    tid: &Value,
    origin: &Value,
    zadanie: &Zadanie,
) -> Result<String, Blad> {
    let Some(nonce) = token_hex(8) else {
        return Err(Blad::Wywolanie(blad_wywolania(
            "OSError",
            "brak losowości systemowej",
        )));
    };
    let st = prot.zapytaj(
        "stamps_enter",
        vec![tid.clone(), Value::String(nonce.clone())],
    )?;
    let st_token = st.get("token").cloned().unwrap_or(Value::Null);
    let wewnatrz = wewnatrz_stempli(prot, tid, origin, &nonce, zadanie);
    let st_exit = prot.zapytaj("stamps_exit", vec![st_token]);
    polacz_wyjscie(wewnatrz, st_exit)
}

fn nowe_konto(prot: &mut Protokol, zadanie: &Zadanie, tid: &Value) -> Result<String, Blad> {
    if zadanie.identyfikator.is_empty() {
        return Ok(blad_json(
            "brak_identyfikatora",
            "Podaj identifier: e-mail albo login konta agenta, którym rejestrujesz konto.",
        ));
    }
    let importy = prot.zapytaj("importy", vec![])?;
    if !importy.get("ok").is_some_and(prawdziwa) {
        let typ = importy
            .get("typ")
            .and_then(Value::as_str)
            .unwrap_or("Exception");
        let tekst = format!(
            "Sejf Hermesa jest niedostępny w tej sesji ({typ}), więc konta z hasłem nie założysz; zgłoś to jednym zdaniem."
        );
        return Ok(blad_json("sejf_niedostepny", &tekst));
    }
    prot.zapytaj(
        "focus_bound_origin",
        vec![
            tid.clone(),
            Value::String(String::new()),
            Value::String("login".to_owned()),
        ],
    )?;
    let strona = prot.zapytaj("current_page_check", vec![tid.clone()])?;
    let obecna = strona.get("obecna").is_some_and(prawdziwa);
    let origin = if obecna {
        strona.get("origin").cloned().unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    if !prawdziwa(&origin) {
        return brak_strony(prot, tid);
    }
    let pin = prot.zapytaj("pinned_enter", vec![tid.clone()])?;
    let pin_token = pin.get("token").cloned().unwrap_or(Value::Null);
    let odmowa = pin.get("odmowa").cloned().unwrap_or(Value::Null);
    let wynik = if odmowa != Value::Null {
        Ok(dumps(&odmowa, false, false, None))
    } else {
        wewnatrz_przypiecia(prot, tid, &origin, zadanie)
    };
    let pin_exit = prot.zapytaj("pinned_exit", vec![pin_token]);
    polacz_wyjscie(wynik, pin_exit)
}

fn obsluz(
    prot: &mut Protokol,
    args: &Value,
    task_id: &Value,
    hook_haslo: bool,
) -> Result<String, Blad> {
    let puste = Map::new();
    let mapa = args.as_object().unwrap_or(&puste);
    let dlugosc: i128 = match mapa.get("dlugosc") {
        Some(v) if prawdziwa(v) => match int_z_wartosci(v) {
            Ok(n) => n,
            Err(e) if e.typ == "TypeError" || e.typ == "ValueError" => i128::from(DLUGOSC),
            Err(e) => return Err(Blad::Wywolanie(e)),
        },
        _ => i128::from(DLUGOSC),
    };
    let znaki = match mapa.get("znaki") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(v) => {
            let tekst = tekst_pythona(v).to_lowercase();
            !matches!(tekst.as_str(), "false" | "0" | "nie")
        }
    };
    let identyfikator = match mapa.get("identifier") {
        Some(v) if prawdziwa(v) => py_strip(&tekst_pythona(v)).to_owned(),
        _ => String::new(),
    };
    let label = match mapa.get("label") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    let tid = if prawdziwa(task_id) {
        task_id.clone()
    } else {
        Value::String("default".to_owned())
    };
    let zadanie = Zadanie {
        identyfikator,
        label,
        dlugosc,
        znaki,
        hook_haslo,
    };
    nowe_konto(prot, &zadanie, &tid)
}

pub(crate) fn main() -> i32 {
    let wejscie = BufReader::new(io::stdin());
    let wyjscie = BufWriter::new(io::stdout());
    let mut prot = Protokol::nowy(wejscie, wyjscie);
    let mut pierwsza = String::new();
    let n = match prot.wejscie.read_line(&mut pierwsza) {
        Ok(n) => n,
        Err(e) => {
            wyslij_blad(&mut prot, "BladProtokolu", &format!("odczyt żądania: {e}"));
            return 1;
        }
    };
    if n == 0 {
        return 1;
    }
    let zadanie: Value = match serde_json::from_str(pierwsza.trim_end_matches(&['\r', '\n'][..])) {
        Ok(v) => v,
        Err(e) => {
            wyslij_blad(&mut prot, "ValueError", &format!("zły JSON żądania: {e}"));
            return 1;
        }
    };
    match zadanie.get("tryb").and_then(Value::as_str).unwrap_or("") {
        "nowe_haslo" => {
            let dlugosc = zadanie
                .get("dlugosc")
                .cloned()
                .unwrap_or_else(|| Value::from(DLUGOSC));
            let znaki = zadanie
                .get("znaki")
                .cloned()
                .unwrap_or(Value::Bool(true));
            match nowe_haslo_z_wartosci(&dlugosc, &znaki) {
                Ok(haslo) => {
                    wyslij_wynik(&mut prot, &haslo);
                    0
                }
                Err(e) => {
                    wyslij_blad(&mut prot, &e.typ, &e.tekst);
                    0
                }
            }
        }
        "schemat" => {
            let schemat = dumps(&schemat_nowe_konto(), false, false, None);
            wyslij_wynik(&mut prot, &schemat);
            0
        }
        "obsluz" => {
            let args = zadanie.get("args").cloned().unwrap_or(Value::Null);
            let tid = zadanie.get("task_id").cloned().unwrap_or(Value::Null);
            let hook_haslo = zadanie.get("hook_haslo").is_some_and(prawdziwa);
            match obsluz(&mut prot, &args, &tid, hook_haslo) {
                Ok(tekst) => {
                    wyslij_wynik(&mut prot, &tekst);
                    0
                }
                Err(Blad::Wywolanie(e)) => {
                    wyslij_wyjatek(&mut prot, &e);
                    0
                }
                Err(Blad::Protokol(p)) => {
                    wyslij_blad(&mut prot, "BladProtokolu", &p);
                    1
                }
            }
        }
        _ => {
            wyslij_blad(&mut prot, "ValueError", "nieznany tryb żądania");
            1
        }
    }
}
