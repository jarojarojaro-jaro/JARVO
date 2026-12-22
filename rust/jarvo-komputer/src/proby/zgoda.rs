//! Testowy styk zgód Komputera (feature `proby`): protokół JSON na stdin/stdout dla testów pytest.
//! Cała logika zgód i bramki jest w `crate::zgoda` i `crate::bramka`; ten plik tylko przekazuje wywołania
//! i dane wstrzyknięte w teście (czas, otoczenie, realna awaria zapisu rejestru).

use std::io::{self, BufRead, Write};
use std::path::Path;
use std::sync::{Mutex, RwLock};
use std::thread;

use serde_json::{json, Map, Value};

use crate::bramka;
use crate::zgoda::{self, BladZgody};

type Blad = (String, String);

const KLUCZE_OTOCZENIA: [&str; 5] = [
    "HERMES_KANBAN_DB",
    "HERMES_KANBAN_HOME",
    "HERMES_HOME",
    "HERMES_KANBAN_BOARD",
    "HERMES_KANBAN_TASK",
];

static ZAPIS: Mutex<()> = Mutex::new(());
/// Zwykłe zadania idą równolegle (odczyt), a podmiana otoczenia dla `tresc_karty`/`powiadomienie_karty`
/// wyłącza wszystkie inne zadania (zapis), żeby `set_var`/`remove_var` nie biegło obok innego wątku.
static OTOCZENIE: RwLock<()> = RwLock::new(());

fn wyslij(wiadomosc: &Value) {
    let Ok(tekst) = serde_json::to_string(wiadomosc) else {
        return;
    };
    let _blokada = ZAPIS.lock().unwrap_or_else(|e| e.into_inner());
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.write_all(b"\n");
    let _ = out.flush();
}

fn odpowiedz(id: u64, wynik: Value) {
    wyslij(&json!({"typ": "odpowiedz", "id": id, "wynik": wynik}));
}

fn blad(id: u64, rodzaj: &str, tekst: &str) {
    wyslij(&json!({"typ": "blad", "id": id, "rodzaj": rodzaj, "tekst": tekst}));
}

fn tekst<'a>(wiadomosc: &'a Value, klucz: &str) -> Result<&'a str, Blad> {
    wiadomosc
        .get(klucz)
        .and_then(Value::as_str)
        .ok_or_else(|| ("TypeError".to_owned(), format!("brak tekstu {klucz}")))
}

fn tekst_opcjonalny<'a>(wiadomosc: &'a Value, klucz: &str) -> Result<Option<&'a str>, Blad> {
    match wiadomosc.get(klucz) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(tekst)) => Ok(Some(tekst.as_str())),
        Some(_) => Err(("TypeError".to_owned(), format!("zły tekst {klucz}"))),
    }
}

fn liczba_f64_opcjonalna(wiadomosc: &Value, klucz: &str) -> Result<Option<f64>, Blad> {
    match wiadomosc.get(klucz) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(liczba)) => liczba
            .as_f64()
            .map(Some)
            .ok_or_else(|| ("ValueError".to_owned(), format!("zła liczba {klucz}"))),
        Some(_) => Err(("TypeError".to_owned(), format!("zła liczba {klucz}"))),
    }
}

fn logiczna(wiadomosc: &Value, klucz: &str, domyslnie: bool) -> bool {
    wiadomosc
        .get(klucz)
        .and_then(Value::as_bool)
        .unwrap_or(domyslnie)
}

fn otoczenie_z(wiadomosc: &Value) -> Option<&Map<String, Value>> {
    wiadomosc.get("env").and_then(Value::as_object)
}

fn blad_zgody(blad: BladZgody) -> Blad {
    match blad {
        BladZgody::RozstrzygnietaProsba => ("RozstrzygnietaProsba".to_owned(), String::new()),
        BladZgody::NieaktualnaProsba => ("NieaktualnaProsba".to_owned(), String::new()),
        BladZgody::Wartosc(tekst) => ("ValueError".to_owned(), tekst),
        BladZgody::Io(tekst) => ("OSError".to_owned(), tekst),
    }
}

/// Podmienia tylko klucze otoczenia używane przez zgody i bramkę na czas jednego wywołania.
/// Wołający trzyma blokadę do zapisu `OTOCZENIE`, więc żaden inny wątek tego styku nie działa w tym czasie.
fn z_otoczeniem<T>(env: Option<&Map<String, Value>>, f: impl FnOnce() -> T) -> T {
    let mut zapamietane: Vec<(&'static str, Option<std::ffi::OsString>)> =
        Vec::with_capacity(KLUCZE_OTOCZENIA.len());
    for klucz in KLUCZE_OTOCZENIA {
        zapamietane.push((klucz, std::env::var_os(klucz)));
    }
    // SAFETY: trzymamy blokadę do zapisu OTOCZENIE; klucze są stałe, a wartości pochodzą z JSON-a testu.
    unsafe {
        for klucz in KLUCZE_OTOCZENIA {
            std::env::remove_var(klucz);
        }
        if let Some(mapa) = env {
            for (klucz, wartosc) in mapa {
                if KLUCZE_OTOCZENIA.contains(&klucz.as_str())
                    && let Some(tekst) = wartosc.as_str()
                {
                    std::env::set_var(klucz.as_str(), tekst);
                }
            }
        }
    }
    let wynik = f();
    // SAFETY: jak wyżej; przywracamy zapamiętane wartości tych samych kluczy.
    unsafe {
        for (klucz, wartosc) in zapamietane {
            match wartosc {
                Some(wartosc) => std::env::set_var(klucz, wartosc),
                None => std::env::remove_var(klucz),
            }
        }
    }
    wynik
}

/// Prawdziwa awaria zapisu w próbie: katalog rejestru staje się tylko do odczytu, więc `zapisz_atomowo`
/// nie utworzy pliku tymczasowego i zwróci prawdziwy błąd systemu (nie podmieniamy odpowiedzi).
#[cfg(unix)]
fn z_awaria_zapisu<T>(
    dane: &Path,
    f: impl FnOnce() -> Result<T, BladZgody>,
) -> Result<T, BladZgody> {
    use std::os::unix::fs::PermissionsExt;
    let plik = zgoda::plik_platnosci(dane);
    let katalog = plik
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let metadane = std::fs::metadata(&katalog).map_err(|e| BladZgody::Io(e.to_string()))?;
    let tryb = metadane.permissions().mode() & 0o7777;
    let mut bez_zapisu = metadane.permissions();
    bez_zapisu.set_mode(tryb & !0o222);
    std::fs::set_permissions(&katalog, bez_zapisu)
        .map_err(|e| BladZgody::Io(e.to_string()))?;
    let wynik = f();
    let mut przywroc = std::fs::metadata(&katalog)
        .map(|m| m.permissions())
        .unwrap_or_else(|_| metadane.permissions());
    przywroc.set_mode(tryb);
    let _ = std::fs::set_permissions(&katalog, przywroc);
    wynik
}

/// Windows: otwarty uchwyt celu bez `FILE_SHARE_DELETE` blokuje podmianę `MoveFileEx` przy zapisie.
#[cfg(windows)]
fn z_awaria_zapisu<T>(
    dane: &Path,
    f: impl FnOnce() -> Result<T, BladZgody>,
) -> Result<T, BladZgody> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
    let plik = zgoda::plik_platnosci(dane);
    let uchwyt = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(&plik)
        .ok();
    let wynik = f();
    drop(uchwyt);
    wynik
}

#[cfg(not(any(unix, windows)))]
fn z_awaria_zapisu<T>(
    _dane: &Path,
    f: impl FnOnce() -> Result<T, BladZgody>,
) -> Result<T, BladZgody> {
    f()
}

fn z_moze_awaria_zapisu<T>(
    awaria: bool,
    dane: &Path,
    f: impl FnOnce() -> Result<T, BladZgody>,
) -> Result<T, BladZgody> {
    if awaria {
        z_awaria_zapisu(dane, f)
    } else {
        f()
    }
}

/// `crate::zgoda::blokada_sejfu` nie ma parametru `teraz`; przy wstrzykniętym zegarze testu robimy tę samą
/// ocenę na wyniku `crate::zgoda::zgody_platnosci` i `crate::zgoda::obejmuje`.
fn blokada_sejfu_z_czasem(dane: &Path, adres: &str, teraz: Option<f64>) -> bool {
    let Some(teraz) = teraz else {
        return zgoda::blokada_sejfu(dane, adres);
    };
    let zgody = match zgoda::zgody_platnosci(dane) {
        Ok(zgody) => zgody,
        Err(_) => return true,
    };
    for z in zgody.iter().rev() {
        let odbiorca = z.get("odbiorca").and_then(Value::as_str).unwrap_or("");
        if zgoda::obejmuje(odbiorca, Some(adres)) {
            let uzyta = !matches!(z.get("uzyta_at"), Some(Value::Null));
            let utworzona = z
                .get("utworzona")
                .and_then(Value::as_f64)
                .unwrap_or(f64::NAN);
            let wazna_do = z
                .get("wazna_do")
                .and_then(Value::as_f64)
                .unwrap_or(f64::NAN);
            return uzyta || !(utworzona <= teraz && teraz < wazna_do);
        }
    }
    false
}

fn obsluz_zadanie(op: &str, wiadomosc: &Value) -> Result<Value, Blad> {
    match op {
        "stale" => Ok(json!({
            "WAZNOSC_PLATNOSCI_S": zgoda::WAZNOSC_PLATNOSCI_S,
            "DOKONCZENIE_PLATNOSCI_S": zgoda::DOKONCZENIE_PLATNOSCI_S,
            "PLIK_PLATNOSCI": zgoda::PLIK_PLATNOSCI,
        })),
        "zgoda_z_tresci" => {
            let body = tekst_opcjonalny(wiadomosc, "body")?;
            let mut lista: Vec<String> = zgoda::zgoda_z_tresci(body).into_iter().collect();
            lista.sort();
            Ok(Value::Array(
                lista.into_iter().map(Value::String).collect(),
            ))
        }
        "prosba_platnosci" => {
            let tresc = tekst_opcjonalny(wiadomosc, "tekst")?;
            Ok(match zgoda::prosba_platnosci(tresc) {
                Some(mapa) => Value::Object(mapa),
                None => Value::Null,
            })
        }
        "niezgodna_platnosc" => {
            let kwota = tekst(wiadomosc, "kwota")?;
            let etykieta = tekst(wiadomosc, "etykieta")?;
            Ok(Value::Bool(zgoda::niezgodna_platnosc(kwota, etykieta)))
        }
        "zapisz_zgode_platnosci" => {
            let dane = Path::new(tekst(wiadomosc, "dane")?);
            let kwota = tekst(wiadomosc, "kwota")?;
            let odbiorca = tekst(wiadomosc, "odbiorca")?;
            let zrodlo = tekst(wiadomosc, "zrodlo")?;
            let teraz = liczba_f64_opcjonalna(wiadomosc, "teraz")?;
            let prosba_at = liczba_f64_opcjonalna(wiadomosc, "prosba_at")?;
            let adresat = tekst_opcjonalny(wiadomosc, "adresat")?.unwrap_or("");
            let odmowa = logiczna(wiadomosc, "odmowa", false);
            let awaria = logiczna(wiadomosc, "awaria_zapisu", false);
            let wynik = z_moze_awaria_zapisu(awaria, dane, || {
                zgoda::zapisz_zgode_platnosci(
                    dane, kwota, odbiorca, zrodlo, teraz, prosba_at, adresat, odmowa,
                )
            });
            match wynik {
                Ok(mapa) => Ok(Value::Object(mapa)),
                Err(blad) => Err(blad_zgody(blad)),
            }
        }
        "zgoda_platnosci" => {
            let dane = Path::new(tekst(wiadomosc, "dane")?);
            let strona = tekst_opcjonalny(wiadomosc, "strona")?;
            let teraz = liczba_f64_opcjonalna(wiadomosc, "teraz")?;
            Ok(match zgoda::zgoda_platnosci(dane, strona, teraz) {
                Some(mapa) => Value::Object(mapa),
                None => Value::Null,
            })
        }
        "zuzyj_zgode_platnosci" => {
            let dane = Path::new(tekst(wiadomosc, "dane")?);
            let ident = tekst(wiadomosc, "ident")?;
            let strona = tekst_opcjonalny(wiadomosc, "strona")?;
            let kto = tekst_opcjonalny(wiadomosc, "kto")?.unwrap_or("");
            let teraz = liczba_f64_opcjonalna(wiadomosc, "teraz")?;
            match zgoda::zuzyj_zgode_platnosci(dane, ident, strona, kto, teraz) {
                Ok(wynik) => Ok(Value::Bool(wynik)),
                Err(blad) => Err(blad_zgody(blad)),
            }
        }
        "zgoda_ze_zrodla" => {
            let dane = Path::new(tekst(wiadomosc, "dane")?);
            let zrodlo = tekst(wiadomosc, "zrodlo")?;
            match zgoda::zgoda_ze_zrodla(dane, zrodlo) {
                Ok(Some(mapa)) => Ok(Value::Object(mapa)),
                Ok(None) => Ok(Value::Null),
                Err(blad) => Err(blad_zgody(blad)),
            }
        }
        "blokada_sejfu" => {
            let dane = Path::new(tekst(wiadomosc, "dane")?);
            let adres = tekst(wiadomosc, "adres")?;
            let teraz = liczba_f64_opcjonalna(wiadomosc, "teraz")?;
            Ok(Value::Bool(blokada_sejfu_z_czasem(dane, adres, teraz)))
        }
        "zgody_do_przekazania" => {
            let dane = Path::new(tekst(wiadomosc, "dane")?);
            let teraz = liczba_f64_opcjonalna(wiadomosc, "teraz")?;
            let wynik = match teraz {
                Some(teraz) => match zgoda::zgody_platnosci(dane) {
                    Ok(zgody) => Ok(zgoda::aktywne_zgody(&zgody, teraz)),
                    Err(blad) => Err(blad),
                },
                None => zgoda::zgody_do_przekazania(dane),
            };
            match wynik {
                Ok(lista) => Ok(Value::Array(
                    lista.into_iter().map(Value::Object).collect(),
                )),
                Err(blad) => Err(blad_zgody(blad)),
            }
        }
        "sciezka_kanbana" => {
            let dane = Path::new(tekst(wiadomosc, "dane")?);
            let tablica = tekst_opcjonalny(wiadomosc, "tablica")?;
            Ok(match zgoda::sciezka_kanbana(dane, tablica) {
                Some(sciezka) => Value::String(sciezka.to_string_lossy().into_owned()),
                None => Value::Null,
            })
        }
        "tresc_karty" => {
            let task_id = tekst(wiadomosc, "task_id")?;
            let baza = tekst_opcjonalny(wiadomosc, "baza")?;
            let env = otoczenie_z(wiadomosc);
            let wynik = z_otoczeniem(env, || {
                let baza_sciezka = baza.map(|s| Path::new(s));
                zgoda::tresc_karty(task_id, baza_sciezka)
            });
            Ok(match wynik {
                Some(tresc) => Value::String(tresc),
                None => Value::Null,
            })
        }
        "powiadomienie_karty" => {
            let env = otoczenie_z(wiadomosc);
            let bajty = z_otoczeniem(env, bramka::powiadomienie_karty);
            Ok(Value::Array(
                bajty
                    .into_iter()
                    .map(|b| Value::from(u64::from(b)))
                    .collect(),
            ))
        }
        "koniec" => Ok(Value::Null),
        _ => Err(("ValueError".to_owned(), format!("nieznana operacja {op}"))),
    }
}

fn czy_wymaga_otoczenia(op: &str) -> bool {
    matches!(op, "tresc_karty" | "powiadomienie_karty")
}

pub(crate) fn main() -> i32 {
    let stdin = io::stdin();
    let mut linie = stdin.lock().lines();
    let mut watki: Vec<thread::JoinHandle<()>> = Vec::new();
    while let Some(linia) = linie.next() {
        let linia = match linia {
            Ok(linia) => linia,
            Err(_) => break,
        };
        if linia.trim().is_empty() {
            continue;
        }
        let wiadomosc: Value = match serde_json::from_str(&linia) {
            Ok(wiadomosc) => wiadomosc,
            Err(_) => continue,
        };
        let id = wiadomosc.get("id").and_then(Value::as_u64).unwrap_or(0);
        let op = wiadomosc
            .get("op")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if op == "koniec" {
            odpowiedz(id, Value::Null);
            break;
        }
        watki.push(thread::spawn(move || {
            let wynik = if czy_wymaga_otoczenia(&op) {
                let _blokada = OTOCZENIE.write().unwrap_or_else(|e| e.into_inner());
                obsluz_zadanie(&op, &wiadomosc)
            } else {
                let _blokada = OTOCZENIE.read().unwrap_or_else(|e| e.into_inner());
                obsluz_zadanie(&op, &wiadomosc)
            };
            match wynik {
                Ok(wynik) => odpowiedz(id, wynik),
                Err((rodzaj, tekst)) => blad(id, &rodzaj, &tekst),
            }
        }));
    }
    for watek in watki {
        let _ = watek.join();
    }
    0
}
