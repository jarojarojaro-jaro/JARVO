//! Rutyna założona w rozmowie: narzędzia i cel tej rozmowy, ostrzeżenie o brakach oraz pulpit tylko z terminalem.
//! Port `zgody/plugin/przypomnienia.py`. Konfiguracja, zadanie i argumenty narzędzia zostają w Pythonie: tu trafiają
//! tylko nazwy i napisy potrzebne do decyzji, a wraca lista zmian do naniesienia.

use std::collections::{BTreeSet, VecDeque};
use std::sync::{LazyLock, Mutex, MutexGuard};

use jarvo_fundament::system::py_strip;
use jarvo_fundament::wzor_py::wzor_py;
use regex::Regex;
use serde_json::{Map, Value, from_value, json};

use crate::urzadzenia::PULPIT_ODCZYT;
use crate::{blok, ile, tekst, wywolaj};

const JEDNO_ZDANIE: &str = "Nie szukaj obejścia: jeśli bez tego nie zrobisz zadania, ostatnią odpowiedzią jest jedno zdanie do właściciela, czego zabrakło.";
const MAKS_SESJI: usize = 512;

/// Toolset, jego nazwa w ostrzeżeniu i słowa polecenia, które o nim mówią. Granice słów są zapisane jako
/// `(?:^|\W)` i `(?:\W|$)`, bo `\b` skrzyni `regex` liczy znaki słowa inaczej niż Python.
static WZMIANKI: LazyLock<[(&str, &str, Regex); 5]> = LazyLock::new(|| {
    [
        (
            "terminal",
            "terminala",
            r"(?i)(?:^|\W)(?:term[iıİ]nal|(?:bash|adb)(?:\W|$))|\.(?:py|sh)(?:\W|$)",
        ),
        (
            "phone",
            "telefonów floty",
            r"(?i)(?:^|\W)(?:telefon(?:[iıİ]e|ach|am[iıİ]|em|ów|u|y)?(?:\W|$)|mcp__phone__|sms)",
        ),
        (
            "komputer",
            "Komputera",
            r"(?:^|\W)(?:narzędzi\w+ `?komputer|Komputer\w* Jarva)",
        ),
        ("pulpit", "pulpitu", r"(?i)(?:^|\W)pulp[iıİ][tc]"),
        (
            "cronjob",
            "zakładania rutyn",
            r"(?i)(?:^|\W)(?:cronjob|załóż\s+(?:\w+\s+)?rutyn|ustaw\s+(?:\w+\s+)?przypomn[iıİ]en[iıİ])",
        ),
    ]
    .map(|(toolset, opis, wzor)| (toolset, opis, Regex::new(&wzor_py(wzor)).expect("wzór wzmianki")))
});
static SLOWO: LazyLock<Regex> = LazyLock::new(|| Regex::new(&wzor_py(r"\w+")).expect("wzór słowa"));

/// Czy model dostał w sesji terminal; najdawniej odświeżona sesja jest na początku.
static TERMINAL: Mutex<VecDeque<(String, bool)>> = Mutex::new(VecDeque::new());

fn sesje() -> MutexGuard<'static, VecDeque<(String, bool)>> {
    TERMINAL.lock().unwrap_or_else(|e| e.into_inner())
}

fn jest(nazwy: &[Value], nazwa: &str) -> bool {
    nazwy.iter().any(|n| n == nazwa)
}

fn zla_odpowiedz(_: serde_json::Error) -> String {
    "przypomnienia: zła odpowiedź styku Hermesa".to_owned()
}

fn zapamietaj(sesja: &str, narzedzia: &[Value]) {
    let terminal = jest(narzedzia, "terminal");
    let mut sesje = sesje();
    let klucz = sesje
        .iter()
        .rposition(|(s, _)| s == sesja)
        .and_then(|i| sesje.remove(i))
        .map_or_else(|| sesja.to_owned(), |(s, _)| s);
    sesje.push_back((klucz, terminal));
    if sesje.len() > MAKS_SESJI {
        sesje.pop_front();
    }
}

/// Program z oknem uruchamia polecenia systemu (makro, konsola, menedżer plików), więc pulpit wymaga terminala.
/// Sesja, której listy narzędzi nie znamy, przechodzi.
fn pulpit(akcja: &str, sesja: &str) -> Value {
    let terminal = sesje().iter().rfind(|(s, _)| s == sesja).is_none_or(|(_, jest)| *jest);
    if terminal || akcja.is_empty() || PULPIT_ODCZYT.contains(&akcja) {
        return Value::Null;
    }
    blok(&format!(
        "ta sesja nie ma terminala, więc nie steruje programami na pulpicie, bo program z oknem uruchamia polecenia \
         systemu tak samo jak terminal. {JEDNO_ZDANIE}"
    ))
}

/// Toolsety tej rozmowy, które rutyna może dostać, i czy rutyna bez własnej listy ma je i tak. Serwerów MCP nie
/// wymieniamy: Hermes dokłada wszystkie włączone, a wymieniony i chwilowo niedostępny zatrzymałby całą rutynę.
fn narzedzia_rozmowy([wylaczone, mcp, mut rozmowa, cron]: [Vec<Value>; 4], zalozenie: bool) -> Value {
    rozmowa.retain(|n| !wylaczone.contains(n) && !mcp.contains(n));
    rozmowa.sort_unstable_by(|a, b| a.as_str().cmp(&b.as_str()));
    rozmowa.dedup();
    // Pominięta lista przy tworzeniu oznacza domyślną, ale przy zmianie oznacza „bez zmian”.
    if zalozenie && rozmowa.iter().all(|n| cron.contains(n)) {
        Value::Null
    } else {
        rozmowa.into()
    }
}

/// Identyfikator nadaje Hermes; rutyny z repo mają nazwy i zostają przy swoich listach narzędzi.
fn z_rozmowy(job_id: &str) -> bool {
    job_id.len() == 12 && job_id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn zmiany(akcja: &str, deliver: bool, catch_up: bool) -> Map<String, Value> {
    let zalozenie = akcja == "create";
    let mut zmiany = Map::new();
    zmiany.insert("action".to_owned(), akcja.into());
    if zalozenie || deliver {
        zmiany.insert("deliver".to_owned(), "local".into());
    }
    if zalozenie && !catch_up {
        zmiany.insert("catch_up".to_owned(), true.into());
    }
    zmiany
}

/// `[zmiany argumentów, platforma]`; platforma `null` = wywołanie inne niż create i update, bez dopisku do wyniku.
fn przygotuj(akcja: &str, deliver: bool, catch_up: bool, bez_agenta: bool, job_id: &str) -> Result<Value, String> {
    let akcja = py_strip(akcja).to_lowercase();
    if !matches!(akcja.as_str(), "create" | "update") {
        return Ok(json!([{"action": akcja}, null]));
    }
    let mut platforma: String = from_value(wywolaj("rozmowa", json!([]))).map_err(zla_odpowiedz)?;
    if platforma.is_empty() {
        platforma.push_str("cli");
    }
    let mut zmiany = zmiany(&akcja, deliver, catch_up);
    let zalozenie = akcja == "create";
    if !bez_agenta && (zalozenie || z_rozmowy(job_id)) {
        let zestawy = from_value(wywolaj("toolsety", json!([platforma]))).map_err(zla_odpowiedz)?;
        zmiany.insert("enabled_toolsets".to_owned(), narzedzia_rozmowy(zestawy, zalozenie));
    }
    Ok(Value::Array(vec![zmiany.into(), platforma.into()]))
}

/// Słowa polecenia o kształcie nazwy narzędzia (`web_search`), jak `\b[a-z]+(?:_[a-z]+)+\b` w Pythonie: dopasowanie
/// między granicami słowa zawsze obejmuje całe słowo.
fn nazwy_narzedzi(polecenie: &str) -> BTreeSet<&str> {
    SLOWO
        .find_iter(polecenie)
        .map(|m| m.as_str())
        .filter(|s| s.contains('_'))
        .filter(|s| {
            s.split('_')
                .all(|c| !c.is_empty() && c.bytes().all(|b| b.is_ascii_lowercase()))
        })
        .collect()
}

type Narzedzia = (Vec<Value>, Vec<Value>, Vec<(String, Option<String>)>);

/// Narzędzia, o których mówi polecenie, a których rutyna nie dostanie.
fn braki(polecenie: &str, (wlaczone, wylaczone, znalezione): Narzedzia) -> Vec<String> {
    let ma = |toolset: &str| jest(&wlaczone, toolset) && !jest(&wylaczone, toolset);
    let mut brak: Vec<String> = WZMIANKI
        .iter()
        .filter(|(toolset, _, wzor)| !ma(toolset) && wzor.is_match(polecenie))
        .map(|(_, opis, _)| (*opis).to_owned())
        .collect();
    for (nazwa, toolset) in znalezione {
        let toolset = toolset.unwrap_or_default();
        if !toolset.is_empty()
            && !ma(&toolset)
            && !WZMIANKI.iter().any(|(znany, _, _)| *znany == toolset)
            && !ma(toolset.strip_prefix("mcp-").unwrap_or(&toolset))
        {
            brak.push(format!("`{nazwa}`"));
        }
    }
    brak
}

fn origin(akcja: &str, platforma: &str, sesja: &str) -> Option<Value> {
    (akcja == "create" && platforma == "api_server" && !sesja.is_empty())
        .then(|| json!({"origin": {"platform": platforma, "chat_id": sesja}}))
}

fn uwaga(job_id: &str, braki: &[String]) -> String {
    format!(
        "Rutyna jest zapisana, ale tego polecenia nie wykona, bo nie dostanie: {}. Popraw teraz polecenie przez \
         cronjob_manage update (job_id={job_id}), żeby obyło się bez tego, albo usuń rutynę i powiedz \
         właścicielowi jednym zdaniem, czego brakuje.",
        braki.join(", ")
    )
}

/// Pola do dopisania w wyniku zapisanej rutyny.
fn dopisz(akcja: &str, platforma: &str, sesja: &str, job_id: &str) -> Result<Value, String> {
    let mut pola = Map::new();
    if let Some(zmiany) = origin(akcja, platforma, sesja) {
        wywolaj("zmien_zadanie", Value::Array(vec![zmiany]));
        pola.insert(
            "wynik".to_owned(),
            "Panel wpisze wynik do tej rozmowy, także gdy nic nowego nie będzie.".into(),
        );
    }
    let (bez_agenta, polecenie): (bool, String) = from_value(wywolaj("zadanie", json!([]))).map_err(zla_odpowiedz)?;
    if bez_agenta {
        return Ok(pola.into());
    }
    let kandydaci = json!([nazwy_narzedzi(&polecenie)]);
    let zestawy = from_value(wywolaj("narzedzia", kandydaci)).map_err(zla_odpowiedz)?;
    let brak = braki(&polecenie, zestawy);
    if !brak.is_empty() {
        pola.insert("uwaga".to_owned(), uwaga(job_id, &brak).into());
    }
    Ok(pola.into())
}

/// Dopisek do odpowiedzi Hermesa na wywołanie narzędzia, którego sesja nie ma: rutyna słyszy od razu, jak ma skończyć.
fn brak_narzedzia(nazwa: &str, odmowa: &str, gdzie: impl FnOnce() -> Value) -> bool {
    !py_strip(nazwa).is_empty() && !odmowa.contains("Did you mean") && gdzie() == "cron"
}

fn logiczny(argumenty: &[Value], indeks: usize, operacja: &str) -> Result<bool, String> {
    argumenty
        .get(indeks)
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("{operacja}: argument {indeks} musi być wartością logiczną"))
}

pub(super) fn dyspozytor(nazwa: &str, argumenty: &[Value]) -> Result<Value, String> {
    match nazwa {
        "przypomnienia.jedno_zdanie" => {
            ile(argumenty, 0, nazwa)?;
            Ok(JEDNO_ZDANIE.into())
        }
        "przypomnienia.zapamietaj" => {
            ile(argumenty, 2, nazwa)?;
            let sesja = tekst(argumenty, 0, nazwa)?;
            let Some(narzedzia) = argumenty[1].as_array() else {
                return Err(format!("{nazwa}: argument 1 musi być listą"));
            };
            zapamietaj(sesja, narzedzia);
            Ok(Value::Null)
        }
        "przypomnienia.pulpit" => {
            ile(argumenty, 2, nazwa)?;
            Ok(pulpit(tekst(argumenty, 0, nazwa)?, tekst(argumenty, 1, nazwa)?))
        }
        "przypomnienia.przygotuj" => {
            ile(argumenty, 5, nazwa)?;
            przygotuj(
                tekst(argumenty, 0, nazwa)?,
                logiczny(argumenty, 1, nazwa)?,
                logiczny(argumenty, 2, nazwa)?,
                logiczny(argumenty, 3, nazwa)?,
                tekst(argumenty, 4, nazwa)?,
            )
        }
        "przypomnienia.dopisz" => {
            ile(argumenty, 4, nazwa)?;
            dopisz(
                tekst(argumenty, 0, nazwa)?,
                tekst(argumenty, 1, nazwa)?,
                tekst(argumenty, 2, nazwa)?,
                tekst(argumenty, 3, nazwa)?,
            )
        }
        "przypomnienia.brak_narzedzia" => {
            ile(argumenty, 2, nazwa)?;
            let dopisz = brak_narzedzia(tekst(argumenty, 0, nazwa)?, tekst(argumenty, 1, nazwa)?, || {
                wywolaj("bez_czlowieka", json!([]))
            });
            Ok(if dopisz {
                format!("\n{JEDNO_ZDANIE}").into()
            } else {
                Value::Null
            })
        }
        _ => Err(format!("nieznana operacja: {nazwa}")),
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn pulpit_bez_terminala_tylko_oglada() {
        let sesja = "przypomnienie";
        zapamietaj(sesja, &[json!("pulpit"), json!("read_file")]);
        for akcja in ["uruchom", "klawisz", "kroki"] {
            let odmowa = pulpit(akcja, sesja);
            assert_eq!(odmowa["action"], "block");
            let tekst = odmowa["message"].as_str().unwrap();
            assert!(tekst.contains("nie ma terminala") && tekst.contains("jedno zdanie"));
        }
        for akcja in ["", "zobacz", "okna", "czekaj"] {
            assert!(pulpit(akcja, sesja).is_null());
        }
        assert!(pulpit("uruchom", "inna").is_null());
        zapamietaj(sesja, &[json!("pulpit"), json!("terminal")]);
        assert!(pulpit("uruchom", sesja).is_null());

        for i in 0..MAKS_SESJI {
            zapamietaj(&i.to_string(), &[]);
        }
        zapamietaj("0", &[]);
        zapamietaj("kolejna", &[]);
        assert_eq!(pulpit("klawisz", "0")["action"], "block");
        assert!(pulpit("klawisz", "1").is_null());
    }

    fn zestawy() -> [Vec<Value>; 4] {
        from_value(json!([
            ["cronjob", "clarify"],
            ["phone"],
            ["terminal", "komputer", "file", "phone", "cronjob"],
            ["file", "phone"]
        ]))
        .unwrap()
    }

    #[test]
    fn przypomnienie_ma_narzedzia_i_rozmowe() {
        assert_eq!(
            Value::Object(zmiany("create", true, false)),
            json!({"action": "create", "deliver": "local", "catch_up": true})
        );
        assert!(!zmiany("create", false, true).contains_key("catch_up"));
        assert_eq!(
            narzedzia_rozmowy(zestawy(), true),
            json!(["file", "komputer", "terminal"])
        );
        assert_eq!(
            origin("create", "api_server", "jarvo_w_1_jarvo").unwrap(),
            json!({"origin": {"platform": "api_server", "chat_id": "jarvo_w_1_jarvo"}})
        );
        assert!(origin("create", "cli", "s").is_none());
        assert!(origin("create", "api_server", "").is_none());
        let dostepne = vec![json!("terminal"), json!("phone")];
        let polecenie = "Sprawdź w terminalu odpowiedź na telefonie.";
        assert!(braki(polecenie, (dostepne, vec![], vec![])).is_empty());
    }

    #[test]
    fn zmiana_rutyny_z_rozmowy_a_rutyna_z_repo() {
        assert!(z_rozmowy("abcdef012345"));
        assert!(!z_rozmowy("jarvo-patrol"));
        assert!(!z_rozmowy("ABCDEF012345"));
        assert!(!zmiany("update", false, false).contains_key("deliver"));
        assert_eq!(zmiany("update", true, false)["deliver"], "local");
        assert!(origin("update", "api_server", "s").is_none());
        let mut zestawy = zestawy();
        zestawy[3] = zestawy[2].clone();
        assert!(narzedzia_rozmowy(zestawy.clone(), true).is_null());
        assert_eq!(
            narzedzia_rozmowy(zestawy, false),
            json!(["file", "komputer", "terminal"])
        );
    }

    #[test]
    fn brak_narzedzia_przy_zakladaniu() {
        let polecenie =
            "Otwórz GIMP na pulpicie i sprawdź. Ustaw kolejne przypomnienie. Otwórz stronę przez browser_exec.";
        let narzedzia = (
            vec![json!("cronjob"), json!("phone")],
            vec![json!("cronjob")],
            vec![
                ("browser_exec".to_owned(), Some("browser".to_owned())),
                ("phone_tap".to_owned(), Some("mcp-phone".to_owned())),
            ],
        );
        assert_eq!(nazwy_narzedzi(polecenie), BTreeSet::from(["browser_exec"]));
        let brak = braki(polecenie, narzedzia);
        assert_eq!(brak, ["pulpitu", "zakładania rutyn", "`browser_exec`"]);
        let rada = uwaga("abcdef012345", &brak);
        assert!(rada.contains("pulpitu, zakładania rutyn, `browser_exec`"));
        assert!(rada.contains("cronjob_manage update (job_id=abcdef012345)"));
        assert_eq!(
            braki("ADB, SMS, Komputer Jarva, PULPİT, załóż rutynę", Default::default()),
            [
                "terminala",
                "telefonów floty",
                "Komputera",
                "pulpitu",
                "zakładania rutyn"
            ]
        );
    }

    #[test]
    fn jedno_zdanie_tylko_dla_rutyny_bez_podpowiedzi() {
        let tekst = "Tool 'terminal' does not exist.";
        assert!(brak_narzedzia("terminal", tekst, || json!("cron")));
        assert!(!brak_narzedzia("terminal", tekst, || Value::Null));
        assert!(!brak_narzedzia("  ", tekst, || panic!("pusta nazwa")));
        let sugestia = "Did you mean terminal?";
        assert!(!brak_narzedzia("terminal", sugestia, || panic!("podpowiedź")));
    }
}
