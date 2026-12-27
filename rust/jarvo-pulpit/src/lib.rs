//! Logika wtyczki `jarvo-pulpit` przeniesiona do Rusta (bez PyO3, bez uruchamiania Pythona).
//!
//! Wykorzystuje już istniejący `jarvo_logika_instalacji::przy_uzyciu` dla `program_z_manifestu`
//! oraz odwzorowuje prawdziwy warunek dostępności silnika `jarvo skrypt silnik` (`rust/jarvo-skrypty/src/silnik.rs`).

use jarvo_logika_instalacji::nadzorca::teraz_epoch;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::otoczenie::Otoczenie;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;
use jarvo_logika_instalacji::pobieracz;
use jarvo_logika_instalacji::przy_uzyciu::{self, BladOperacji};
use serde_json::{Map, Value, json};

pub(crate) const NAZWA: &str = "jarvo-pulpit";
pub(crate) const BEZCZYNNOSC: f64 = 900.0;
pub(crate) const ZAJETE_S: f64 = 120.0;
pub(crate) const ZRZUTY: usize = 20;
pub(crate) const DZIALANIA: &[&str] = &[
    "klik",
    "pisz",
    "klawisz",
    "przewin",
    "przeciagnij",
    "aktywuj",
    "zamknij",
    "uruchom",
    "kroki",
];
pub(crate) const AKCJE: &[&str] = &[
    "zobacz",
    "klik",
    "pisz",
    "klawisz",
    "przewin",
    "przeciagnij",
    "okna",
    "aktywuj",
    "zamknij",
    "uruchom",
    "czekaj",
    "kroki",
];
pub(crate) const Z_MANIFESTU: &[&str] = &["kdenlive", "inkscape"];

pub(crate) fn schemat() -> Value {
    json!({
        "name": "pulpit",
        "description": concat!(
            "Pulpit serwera (ekran :0, właściciel widzi go na żywo przez VNC): programy z oknami jak człowiek. ",
            "Pętla: uruchom albo aktywuj → zobacz (zrzut z numerami elementów aktywnego okna i ich lista) → klik, pisz, ",
            "klawisz, przewin, przeciagnij (cel: numer z ostatniego zobacz albo xy z obrazu) → paragon po działaniu mówi, ",
            "co się zmieniło; kroki: kilka działań w jednym wywołaniu. Współrzędne zawsze jak na obrazie z zobacz ",
            "(cały ekran 1280×720), obszar powiększa fragment w tych samych współrzędnych. Strony w Komputerze Jarva ",
            "robisz narzędziem komputer, polecenia narzędziem terminal; pulpit jest do programów z oknami (GIMP, ",
            "LibreOffice, Kdenlive, Inkscape, edytor HQ w przeglądarce) i do sprawdzenia wyniku na ekranie."
        ),
        "parameters": {
            "type": "object",
            "properties": {
                "akcja": {"type": "string", "enum": AKCJE},
                "numer": {"type": "integer", "description": "Element z ostatniego zobacz (klik, pisz, przewin, przeciagnij)."},
                "xy": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2,
                       "description": "Punkt [x, y] z obrazu zobacz, gdy element nie ma numeru (płótno, oś czasu)."},
                "przycisk": {"type": "string", "enum": ["lewy", "prawy", "srodkowy"], "description": "Dla klik (domyślnie lewy)."},
                "podwojny": {"type": "boolean", "description": "Dla klik: podwójne kliknięcie."},
                "tekst": {"type": "string", "description": "Dla pisz: tekst (polskie znaki, \\n to Enter). Dla czekaj: napis, na który czekasz w aktywnym oknie."},
                "zamien": {"type": "boolean", "description": "Dla pisz: najpierw zaznacz całą zawartość pola (ctrl+a)."},
                "klawisz": {"type": "string", "description": "Dla klawisz: np. Return, Escape, Tab, ctrl+s, ctrl+shift+z, alt+F4, Down."},
                "razy": {"type": "integer", "description": "Dla klawisz: ile razy (1–50)."},
                "kierunek": {"type": "string", "enum": ["gora", "dol", "lewo", "prawo"], "description": "Dla przewin."},
                "ile": {"type": "integer", "description": "Dla przewin: ile ząbków kółka (1–30, domyślnie 3)."},
                "do_numer": {"type": "integer", "description": "Dla przeciagnij: element docelowy."},
                "do_xy": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2,
                          "description": "Dla przeciagnij: punkt docelowy [x, y] z obrazu."},
                "okno": {"type": "string", "description": "Dla aktywuj i zamknij: fragment tytułu albo id z akcji okna. Dla czekaj: czekasz, aż okno o takim tytule się pojawi (albo zniknie)."},
                "program": {"type": "string", "description": "Dla uruchom: gimp, calc, writer, impress, draw, libreoffice, mousepad, thunar, ristretto, parole, firefox (przeglądarka, np. edytor HQ), kdenlive, inkscape (pierwsze uruchomienie pobiera program)."},
                "argumenty": {"type": "array", "items": {"type": "string"}, "description": "Dla uruchom: pełne ścieżki plików do otwarcia albo adres (bez opcji programu)."},
                "obszar": {"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4, "description": "Dla zobacz: [x, y, szerokość, wysokość] z obrazu: ten fragment w pełnej rozdzielczości."},
                "maks": {"type": "integer", "description": "Dla zobacz: ile elementów na liście (domyślnie 60, najwyżej 200)."},
                "elementy": {"type": "boolean", "description": "Dla zobacz: false = sam obraz, bez listy elementów."},
                "zniknie": {"type": "boolean", "description": "Dla czekaj: czekaj, aż tekst albo okno zniknie."},
                "sekundy": {"type": "number", "description": "Dla czekaj (do 60, domyślnie 10) i uruchom (do 180, domyślnie 60)."},
                "kroki": {"type": "array", "maxItems": 20, "items": {"type": "object"}, "description": "Dla kroki, po kolei, te same pola co pojedyncze akcje: [{\"akcja\": \"klik\", \"numer\": 12}, {\"akcja\": \"pisz\", \"tekst\": \"Tytuł\"}, {\"akcja\": \"klawisz\", \"klawisz\": \"Return\"}, {\"akcja\": \"czekaj\", \"okno\": \"Eksport\"}]. Paczka staje na pierwszym błędzie albo odmowie."},
                "zobacz_po": {"type": "boolean", "description": "Dla kroki: po ostatnim kroku zrzut i lista elementów."}
            },
            "required": ["akcja"]
        }
    })
}

const CZASY: [(&str, f64); 4] = [("uruchom", 200.0), ("czekaj", 75.0), ("pisz", 300.0), ("kroki", 400.0)];

pub fn czasy() -> Value {
    CZASY.into_iter().map(|(k, v)| (k.to_owned(), Value::from(v))).collect()
}

fn binarka(dane: &Value) -> String {
    let proba = system::py_strip(dane["proba"].as_str().unwrap_or_default());
    if !proba.is_empty() {
        return proba.to_owned();
    }
    let plugin = Path::new(dane["plugin"].as_str().unwrap_or_default());
    let app = dane["repo"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(Path::new)
        .or_else(|| plugin.ancestors().nth(2).filter(|_| plugin.ends_with("pulpit/plugin")));
    let Some(app) = app else {
        return "jarvo".to_owned();
    };
    system::pathlib(app.as_os_str())
        .join("bin")
        .join(if cfg!(windows) { "jarvo.exe" } else { "jarvo" })
        .to_string_lossy()
        .into_owned()
}

fn ekran(env: &Value) -> &str {
    ["JARVO_PULPIT_DISPLAY", "DISPLAY"]
        .into_iter()
        .find_map(|k| env[k].as_str().filter(|s| !s.is_empty()))
        .unwrap_or(":0")
}

fn blad(odmowa: bool, powod: &str) -> Value {
    let pref = if odmowa { "ODMOWA: " } else { "BŁĄD pulpit: " };
    Value::String(format!("{pref}{powod}"))
}

/// Plan przed wejściem do silnika. Programy z manifestu wolno przygotować dopiero po zajęciu pulpitu.
fn plan(dane: &Value) -> Value {
    let args = &dane["args"];
    let akcja = match args.get("akcja").filter(|v| prawdziwa(v)) {
        None => "zobacz",
        Some(v) => v.as_str().unwrap_or_default(),
    };
    if !AKCJE.contains(&akcja) {
        return blad(false, &format!("akcja {}", AKCJE.join(", ")));
    }
    let klucz = DZIALANIA.contains(&akcja).then(|| {
        let id = ["session_id", "task_id"]
            .into_iter()
            .find_map(|k| dane.get(k).filter(|v| prawdziwa(v)))
            .map(tekst_pythona)
            .unwrap_or_default();
        format!("{}:{id}", dane["pid"])
    });
    let czas = CZASY.iter().find(|(k, _)| *k == akcja).map_or(60.0, |(_, t)| *t);
    let mut programy = Vec::new();
    let mut dodaj = |indeks: Option<usize>, krok: &Value| {
        if krok["akcja"] == "uruchom"
            && let Some(nazwa) = krok["program"].as_str()
        {
            let nazwa = system::py_strip(nazwa).to_lowercase();
            if Z_MANIFESTU.contains(&nazwa.as_str()) {
                programy.push(json!([indeks, nazwa]));
            }
        }
    };
    dodaj(None, args);
    if let Some(kroki) = args["kroki"].as_array() {
        for (i, krok) in kroki.iter().enumerate() {
            dodaj(Some(i), krok);
        }
    }
    json!({"klucz": klucz, "czas": czas, "programy": programy})
}

fn env_str(env: &Value, klucz: &str) -> String {
    env.get(klucz).and_then(Value::as_str).unwrap_or("").to_owned()
}

pub(crate) fn katalog_stanu(env: &Value) -> Result<PathBuf, Blad> {
    let root = env_str(env, "JARVO_ROOT").trim().to_owned();
    let k = if !root.is_empty() {
        PathBuf::from(root).join("stan").join("pulpit")
    } else {
        #[cfg(unix)]
        let uid = {
            // SAFETY: getuid nie ma warunków wstępnych i zawsze zwraca UID bieżącego procesu.
            unsafe { libc::getuid() }
        };
        #[cfg(not(unix))]
        let uid = 0u32;
        std::env::temp_dir().join(format!("jarvo-pulpit-{uid}"))
    };
    fs::create_dir_all(&k).map_err(Blad::bez_sciezki)?;
    Ok(k)
}

pub(crate) fn kto(env: &Value) -> String {
    let hh = env_str(env, "HERMES_HOME");
    let dom = Path::new(if hh.is_empty() { "." } else { &hh });
    let profil = if dom.parent().and_then(Path::file_name).and_then(|n| n.to_str()) == Some("profiles") {
        dom.file_name().and_then(|n| n.to_str()).unwrap_or("jarvo")
    } else {
        "jarvo"
    };
    let karta = env_str(env, "HERMES_KANBAN_TASK").trim().to_owned();
    if karta.is_empty() {
        profil.to_owned()
    } else {
        format!("{profil} (zadanie {karta})")
    }
}

#[cfg(unix)]
fn zablokuj_plik(plik: &fs::File) -> io::Result<()> {
    use std::os::unix::io::AsRawFd;
    // SAFETY: fd pochodzi z otwartego pliku; LOCK_EX blokuje do zamknięcia pliku.
    let rc = unsafe { libc::flock(plik.as_raw_fd(), libc::LOCK_EX) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(unix))]
fn zablokuj_plik(_plik: &fs::File) -> io::Result<()> {
    Ok(())
}

/// Pulpit dla zadania `klucz`; zwraca `Some(powód_odmowy)`, gdy inne zadanie działało w ostatnich `ZAJETE_S` s.
pub(crate) fn zajmij(klucz: &str, teraz: Option<f64>, env: &Value) -> Result<Option<String>, Blad> {
    let teraz = teraz.unwrap_or_else(teraz_epoch);
    let kat = katalog_stanu(env)?;
    let plik = kat.join("zamek.json");
    let lock_path = kat.join("zamek.lock");
    let zamek = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(Blad::bez_sciezki)?;
    zablokuj_plik(&zamek).map_err(Blad::bez_sciezki)?;

    let stan: Value = fs::read_to_string(&plik)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| Value::Object(Map::new()));

    let stary_klucz = stan.get("klucz").filter(|v| !v.is_null());
    let inny = match stary_klucz {
        None => false,
        Some(Value::String(s)) => s != klucz,
        Some(v) => tekst_pythona(v) != klucz,
    };
    let stary_czas = stan
        .get("czas")
        .and_then(|v| match v {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.parse::<f64>().ok(),
            _ => None,
        })
        .unwrap_or(0.0);

    if inny && teraz - stary_czas < ZAJETE_S {
        let minelo = (teraz - stary_czas) as i64;
        let zostalo = (ZAJETE_S - (teraz - stary_czas)) as i64;
        let kto_txt = stan
            .get("kto")
            .filter(|v| match v {
                Value::Null => false,
                Value::String(s) => !s.is_empty(),
                _ => true,
            })
            .map(tekst_pythona)
            .unwrap_or_else(|| "inny agent".to_owned());
        return Ok(Some(format!(
            "pulpit zajęty: pracuje na nim {kto_txt} (ostatnie działanie {minelo} s temu); zwolni się najpóźniej za {zostalo} s: zrób w tym czasie inną część zadania albo czekaj i spróbuj ponownie"
        )));
    }

    let nowy = json!({"klucz": klucz, "kto": kto(env), "czas": teraz});
    let tmp = plik.with_extension("tmp");
    let dane = serde_json::to_string(&nowy).map_err(|e| Blad::komunikat(Rodzaj::Runtime, e.to_string()))?;
    fs::write(&tmp, dane.as_bytes()).map_err(Blad::bez_sciezki)?;
    fs::rename(&tmp, &plik).map_err(Blad::bez_sciezki)?;
    Ok(None)
}

struct EnvMapa(HashMap<String, OsString>);

impl Otoczenie for EnvMapa {
    fn surowa(&self, nazwa: &str) -> Option<OsString> {
        self.0.get(nazwa).cloned().or_else(|| std::env::var_os(nazwa))
    }
}

/// Pełna ścieżka programu `nazwa` (Kdenlive, Inkscape) przez istniejący w Ruście `przy_uzyciu` (zero Pythona).
pub(crate) fn program_z_manifestu(nazwa: &str, env: &Value) -> Result<Vec<String>, Blad> {
    let root_raw = env_str(env, "JARVO_ROOT").trim().to_owned();
    let root = if !root_raw.is_empty() {
        system::pathlib(OsStr::new(&root_raw))
    } else {
        let dom = system::dom()?;
        system::pathlib(dom.join(".local").join("share").join("jarvo").as_os_str())
    };
    let current = root.join("program").join("current.json");
    let brak = || {
        Blad::komunikat(
            Rodzaj::Runtime,
            format!("{nazwa}: brak instalacji natywnej Jarva w {}", root.display()),
        )
    };
    let tekst = przenosne::czytaj_tekst(&current, Kodowanie::Utf8, 10).map_err(|_| brak())?;
    let dane: Value = serde_json::from_str(&tekst).map_err(|_| brak())?;
    let Some(app_str) = dane.get("app").and_then(Value::as_str) else {
        return Err(brak());
    };
    let app = system::pathlib(OsStr::new(app_str));

    let mut mapa = HashMap::new();
    mapa.insert("JARVO_ROOT".to_owned(), OsString::from(root.as_os_str()));
    if let Some(obj) = env.as_object() {
        for (k, v) in obj {
            if let Some(s) = v.as_str() {
                mapa.insert(k.clone(), OsString::from(s));
            }
        }
    }
    let env_u = EnvMapa(mapa);
    let u = przy_uzyciu::uklad(&env_u)?;
    let mut sasiedzi = przy_uzyciu::NatywniSasiedzi;
    let mut wyjscie = pobieracz::Stderr;
    let mut log = |_t: &str| -> Result<(), BladOperacji> { Ok(()) };
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    let zadanie = przy_uzyciu::Zadanie {
        u: &u,
        nazwa,
        app: Some(app.as_path()),
        platforma: None,
        app_domyslny: app.as_path(),
        pasek: false,
    };
    let wpis =
        przy_uzyciu::narzedzie::<BladOperacji, _>(&zadanie, &mut log, &mut wyjscie, &mut sasiedzi, &mut przerwanie)
            .map_err(|e| Blad::komunikat(Rodzaj::Runtime, format!("{nazwa} nie jest gotowy: {e}")))?;
    let program = przy_uzyciu::program_narzedzia(Some(&wpis), nazwa)?
        .ok_or_else(|| Blad::komunikat(Rodzaj::Runtime, format!("{nazwa} nie jest gotowy: nieznany błąd")))?;
    Ok(vec![program.to_string_lossy().into_owned()])
}

fn uuid4_hex() -> String {
    let mut buf = [0u8; 16];
    let _ = getrandom::getrandom(&mut buf);
    buf[6] = (buf[6] & 0x0f) | 0x40;
    buf[8] = (buf[8] & 0x3f) | 0x80;
    let mut out = String::with_capacity(32);
    for b in buf {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Zapis kopii zrzutu w cache obrazów (najwyżej `ZRZUTY` plików `pulpit_*.jpg`).
pub(crate) fn zapisz_zrzut(b64: &str, cache_dir: Option<&Path>, env: &Value) -> Option<String> {
    let k = match cache_dir {
        Some(p) => p.to_path_buf(),
        None => {
            let hh = env_str(env, "HERMES_HOME");
            let baza = if hh.is_empty() {
                std::env::temp_dir()
            } else {
                PathBuf::from(hh)
            };
            baza.join("cache").join("images")
        }
    };
    fs::create_dir_all(&k).ok()?;
    let mut stare: Vec<(SystemTime, PathBuf)> = fs::read_dir(&k)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let s = name.to_string_lossy();
            if s.starts_with("pulpit_") && s.ends_with(".jpg") {
                let mtime = e.metadata().ok()?.modified().ok()?;
                Some((mtime, e.path()))
            } else {
                None
            }
        })
        .collect();
    stare.sort_by_key(|(t, _)| *t);
    let do_usuniecia = stare.len().saturating_sub(ZRZUTY - 1);
    for (_, p) in stare.into_iter().take(do_usuniecia) {
        let _ = fs::remove_file(p);
    }
    let dane = BASE64.decode(b64.as_bytes()).ok()?;
    let cel = k.join(format!("pulpit_{}.jpg", uuid4_hex()));
    fs::write(&cel, &dane).ok()?;
    Some(cel.to_string_lossy().into_owned())
}

/// Formatowanie odpowiedzi silnika dla modelu (tekst błędu/odmowy albo koperta `_multimodal`).
pub(crate) fn wynik(odp: &Value, obraz_natywnie: bool, cache_dir: Option<&Path>, env: &Value) -> Value {
    let ok = odp.get("ok").is_some_and(prawdziwa);
    if !ok {
        let odmowa = odp.get("odmowa").is_some_and(prawdziwa);
        let powod = odp
            .get("blad")
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_else(|| "nieznany błąd".to_owned());
        return blad(odmowa, &powod);
    }
    let mut tekst = odp
        .get("tekst")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_else(|| "ok".to_owned());
    let b64 = odp.get("obraz").filter(|v| prawdziwa(v)).and_then(Value::as_str);
    let Some(b64) = b64 else {
        return Value::String(tekst);
    };
    let sciezka = zapisz_zrzut(b64, cache_dir, env);
    if let Some(sc) = &sciezka {
        tekst.push_str(&format!("\nzrzut: {sc}"));
    }
    if !obraz_natywnie {
        tekst.push_str("\n(obraz nie idzie do Ciebie wprost: obejrzysz go vision_analyze tej ścieżki)");
        return Value::String(tekst);
    }
    let mut meta = Map::new();
    meta.insert("szer".to_owned(), odp.get("szer").cloned().unwrap_or(Value::Null));
    meta.insert("wys".to_owned(), odp.get("wys").cloned().unwrap_or(Value::Null));
    if let Some(sc) = sciezka {
        meta.insert("zrzut".to_owned(), Value::String(sc));
    }
    json!({
        "_multimodal": true,
        "content": [
            {"type": "text", "text": tekst},
            {"type": "image_url", "image_url": {"url": format!("data:image/jpeg;base64,{b64}")}}
        ],
        "text_summary": tekst,
        "meta": meta
    })
}

/// Biblioteki, bez których `jarvo skrypt silnik` nie ruszy (`Pulpit::nowy`); reszta przychodzi razem z nimi.
const BIBLIOTEKI: [&str; 3] = ["libgdk-3.so.0", "libwnck-3.so.0", "libatspi.so.0"];

/// Czy spis bibliotek systemu (`/etc/ld.so.cache`, nazwy rozdzielone zerem) ma wszystkie potrzebne. Bez `dlopen`, bo
/// ten kod działa w procesie Hermesa i nie ma do niego wciągać GTK.
fn ma_biblioteki(spis: &[u8]) -> bool {
    BIBLIOTEKI
        .iter()
        .all(|b| spis.split(|z| *z == 0).any(|n| n.ends_with(b.as_bytes())))
}

/// Prawdziwy warunek dostępności nowego silnika `jarvo skrypt silnik` (bez dotykania ekranu `:0`,
/// bez wymagania `/usr/bin/python3` ani `jarvo skrypt silnik`).
pub(crate) fn dostepny(binarka: &str, env: &Value) -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    let bin_ok = if binarka.contains('/') {
        let p = Path::new(binarka);
        p.is_file()
    } else {
        system::ktory(OsStr::new(binarka), None).is_some()
    };
    if !bin_ok {
        return false;
    }
    let ma_ekran = !env_str(env, "JARVO_PULPIT_DISPLAY").is_empty()
        || !env_str(env, "DISPLAY").is_empty()
        || Path::new("/tmp/.X11-unix/X0").exists();
    if !ma_ekran {
        return false;
    }
    fs::read("/etc/ld.so.cache").is_ok_and(|spis| ma_biblioteki(&spis))
}

/// Dyspozytor operacji JSON `pulpit.*` wywoływany przez `jarvo_hak`.
pub fn dyspozytor(nazwa: &str, dane: &Value) -> Result<Value, Blad> {
    let pusty = Value::Object(Map::new());
    let env = dane.get("env").unwrap_or(&pusty);
    match nazwa {
        "pulpit.stale" => Ok(json!({
            "nazwa": NAZWA,
            "bezczynnosc": BEZCZYNNOSC,
            "zajete_s": ZAJETE_S,
            "zrzuty": ZRZUTY,
            "czasy": czasy(),
            "dzialania": DZIALANIA,
            "akcje": AKCJE,
            "z_manifestu": Z_MANIFESTU,
            "schemat": schemat(),
            "env": ["JARVO_ROOT", "HERMES_HOME", "HERMES_KANBAN_TASK", "JARVO_PULPIT_DISPLAY",
                    "DISPLAY", "JARVO_HERMES_PYTHON", "HOME", "USERPROFILE", "PATH", "TMPDIR", "TEMP", "TMP"],
        })),
        "pulpit.binarka" => Ok(Value::String(binarka(dane))),
        "pulpit.ekran" => Ok(Value::from(ekran(env))),
        "pulpit.plan" => Ok(plan(dane)),
        "pulpit.blad" => Ok(blad(
            prawdziwa(&dane["odmowa"]),
            dane["powod"].as_str().unwrap_or_default(),
        )),
        "pulpit.katalog_stanu" => Ok(Value::String(katalog_stanu(env)?.to_string_lossy().into_owned())),
        "pulpit.kto" => Ok(Value::String(kto(env))),
        "pulpit.zajmij" => {
            let klucz = dane.get("klucz").and_then(Value::as_str).unwrap_or("");
            let teraz = dane.get("teraz").and_then(Value::as_f64);
            Ok(zajmij(klucz, teraz, env)?.map_or(Value::Null, Value::String))
        }
        "pulpit.program_z_manifestu" => {
            let program = dane.get("nazwa").and_then(Value::as_str).unwrap_or("");
            let lista = program_z_manifestu(program, env)?;
            Ok(Value::Array(lista.into_iter().map(Value::String).collect()))
        }
        "pulpit.zapisz_zrzut" => {
            let b64 = dane.get("b64").and_then(Value::as_str).unwrap_or("");
            let cache_dir = dane
                .get("cache_dir")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            Ok(zapisz_zrzut(b64, cache_dir.as_deref(), env).map_or(Value::Null, Value::String))
        }
        "pulpit.wynik" => {
            let odp = dane.get("odp").unwrap_or(&pusty);
            let natywnie = dane.get("obraz_natywnie").and_then(Value::as_bool).unwrap_or(true);
            let cache_dir = dane
                .get("cache_dir")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            Ok(wynik(odp, natywnie, cache_dir.as_deref(), env))
        }
        "pulpit.dostepny" => {
            let binarka = dane.get("binarka").and_then(Value::as_str).unwrap_or("");
            Ok(Value::Bool(dostepny(binarka, env)))
        }
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana operacja: {nazwa}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_klikniecia_i_odmowa_przed_silnikiem() {
        let klik = json!({"pid": 42, "session_id": "s1", "task_id": "t_9", "args": {"akcja": "klik", "numer": 3}});
        let plan = dyspozytor("pulpit.plan", &klik).unwrap();
        assert_eq!(plan["klucz"], "42:s1");
        assert_eq!(plan["czas"], 60.0);
        let zajete = json!({"odmowa": true, "powod": "pulpit zajęty: test"});
        assert_eq!(
            dyspozytor("pulpit.blad", &zajete).unwrap(),
            "ODMOWA: pulpit zajęty: test"
        );
        assert_eq!(
            dyspozytor("pulpit.plan", &json!({"args": {"akcja": "rm"}})).unwrap(),
            "BŁĄD pulpit: akcja zobacz, klik, pisz, klawisz, przewin, przeciagnij, okna, aktywuj, zamknij, uruchom, czekaj, kroki"
        );
        for args in [json!({}), json!({"akcja": "okna"}), json!({"akcja": "zobacz"})] {
            let plan = dyspozytor("pulpit.plan", &json!({"args": args})).unwrap();
            assert_eq!(plan, json!({"klucz": null, "czas": 60.0, "programy": []}));
        }
    }

    #[test]
    fn plan_programow_z_manifestu_i_czasy() {
        let kroki = json!({"akcja": "kroki", "kroki": [
            null, {"akcja": "klik", "program": "inkscape"}, {"akcja": "uruchom", "program": "  Inkscape "},
            {"akcja": "uruchom", "program": "inne"}
        ]});
        let p = plan(&json!({"pid": 42, "session_id": "", "task_id": "t_9", "args": kroki}));
        assert_eq!(
            p,
            json!({"klucz": "42:t_9", "czas": 400.0, "programy": [[2, "inkscape"]]})
        );
        let p = plan(&json!({"pid": 42, "args": {"akcja": "uruchom", "program": "KDENLIVE"}}));
        assert_eq!(
            p,
            json!({"klucz": "42:", "czas": 200.0, "programy": [[null, "kdenlive"]]})
        );
        for (akcja, czas) in [("pisz", 300.0), ("czekaj", 75.0)] {
            assert_eq!(plan(&json!({"args": {"akcja": akcja}}))["czas"], czas);
        }
        let blad = dyspozytor("pulpit.blad", &json!({"powod": "kdenlive: brak instalacji natywnej"})).unwrap();
        assert_eq!(blad, "BŁĄD pulpit: kdenlive: brak instalacji natywnej");
    }

    #[test]
    fn binarka_i_ekran_silnika() {
        let nazwa = if cfg!(windows) { "jarvo.exe" } else { "jarvo" };
        let mut dane = json!({"plugin": "app/pulpit/plugin", "proba": "  "});
        assert_eq!(Path::new(&binarka(&dane)), Path::new("app/bin").join(nazwa));
        dane["repo"] = json!("inne");
        assert_eq!(Path::new(&binarka(&dane)), Path::new("inne/bin").join(nazwa));
        dane["proba"] = json!("  /tmp/brak-jarvo  ");
        assert_eq!(dyspozytor("pulpit.binarka", &dane).unwrap(), "/tmp/brak-jarvo");
        assert_eq!(binarka(&json!({"plugin": "inne/plugin"})), "jarvo");
        let dane = json!({"env": {"JARVO_PULPIT_DISPLAY": ":99", "DISPLAY": ":1"}});
        assert_eq!(dyspozytor("pulpit.ekran", &dane).unwrap(), ":99");
        assert_eq!(ekran(&json!({"JARVO_PULPIT_DISPLAY": "", "DISPLAY": ":1"})), ":1");
        assert_eq!(ekran(&json!({})), ":0");
    }

    #[test]
    fn zamek_i_odmowa() {
        let dir = std::env::temp_dir().join(format!("jarvo-pulpit-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let env = json!({
            "JARVO_ROOT": dir.to_string_lossy(),
            "HERMES_HOME": "/x/profiles/jarvo-wideo",
            "HERMES_KANBAN_TASK": "t_9",
        });
        assert_eq!(zajmij("a", Some(1000.0), &env).unwrap(), None);
        assert_eq!(zajmij("a", Some(1010.0), &env).unwrap(), None);
        let powod = zajmij("b", Some(1050.0), &env).unwrap().unwrap();
        assert!(powod.contains("jarvo-wideo (zadanie t_9)"));
        assert!(powod.contains("40 s temu"));
        assert!(powod.contains("80 s"));
        assert_eq!(zajmij("b", Some(1010.0 + ZAJETE_S + 1.0), &env).unwrap(), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn wynik_multimodal_i_rotacja_zrzutow() {
        let dir = std::env::temp_dir().join(format!("jarvo-pulpit-zrzut-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let cache = dir.join("cache").join("images");
        let env = json!({"HERMES_HOME": dir.to_string_lossy()});
        let b64 = BASE64.encode(b"\xff\xd8\xff jpeg");

        let w = wynik(
            &json!({"ok": true, "tekst": "lista", "obraz": b64, "szer": 1280, "wys": 720}),
            true,
            None,
            &env,
        );
        assert_eq!(w["_multimodal"], true);
        assert_eq!(w["meta"]["szer"], 1280);
        assert!(w["text_summary"].as_str().unwrap().contains("zrzut: "));
        assert_eq!(w["content"][0]["type"], "text");
        assert_eq!(
            w["content"][1]["image_url"]["url"],
            format!("data:image/jpeg;base64,{b64}")
        );
        let mut pliki = fs::read_dir(&cache).unwrap();
        let plik = pliki.next().unwrap().unwrap();
        assert!(pliki.next().is_none());
        let nazwa = plik.file_name();
        let nazwa = nazwa.to_str().unwrap();
        assert!(nazwa.starts_with("pulpit_") && nazwa.ends_with(".jpg"));
        assert_eq!(fs::read(plik.path()).unwrap(), b"\xff\xd8\xff jpeg");
        assert_eq!(
            wynik(&json!({"ok": true, "tekst": "ok klik"}), true, None, &env),
            "ok klik"
        );

        for _ in 0..23 {
            zapisz_zrzut(&b64, Some(&cache), &env).unwrap();
        }
        assert_eq!(fs::read_dir(&cache).unwrap().count(), ZRZUTY);

        let t = wynik(
            &json!({"ok": true, "tekst": "lista", "obraz": b64}),
            false,
            Some(&cache),
            &env,
        );
        assert!(t.as_str().unwrap().contains("vision_analyze"));
        assert_eq!(
            wynik(
                &json!({"ok": false, "odmowa": true, "blad": "płatność"}),
                true,
                Some(&cache),
                &env
            ),
            "ODMOWA: płatność"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn akcje_pulpitu_i_odmowa_dla_zajetego_ekranu() {
        let stale = dyspozytor("pulpit.stale", &json!({})).unwrap();
        let akcje = stale["akcje"].as_array().unwrap();
        assert!(!akcje.contains(&json!("rm")));
        assert!(stale["dzialania"].as_array().unwrap().contains(&json!("klik")));
        let odmowa = json!({"odp": {"ok": false, "odmowa": true, "blad": "pulpit zajęty: test"}});
        assert_eq!(
            dyspozytor("pulpit.wynik", &odmowa).unwrap(),
            "ODMOWA: pulpit zajęty: test"
        );
    }

    #[test]
    fn odpowiedzi_silnika_dla_okien_zrzutu_i_klikniecia() {
        let dir = std::env::temp_dir().join(format!("jarvo-pulpit-{}", uuid4_hex()));
        for (id, tekst) in [(1, "akcja okna"), (3, "akcja klik")] {
            let dane = json!({"odp": {"ok": true, "id": id, "tekst": tekst}});
            assert_eq!(dyspozytor("pulpit.wynik", &dane).unwrap(), tekst);
        }
        let dane = json!({
            "env": {"HERMES_HOME": dir},
            "odp": {"ok": true, "id": 2, "tekst": "akcja zobacz", "obraz": "QUJD", "szer": 1280, "wys": 720}
        });
        let w = dyspozytor("pulpit.wynik", &dane).unwrap();
        assert_eq!(w["_multimodal"], true);
        assert_eq!(w["content"][1]["image_url"]["url"], "data:image/jpeg;base64,QUJD");
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn ekran_bez_binarki_nie_udostepnia_pulpitu() {
        let brak = std::env::temp_dir().join(uuid4_hex()).join("brak-jarvo");
        let dane = json!({"env": {"JARVO_PULPIT_DISPLAY": ":99"}, "binarka": brak});
        assert_eq!(dyspozytor("pulpit.dostepny", &dane).unwrap(), false);
    }

    #[test]
    fn program_z_manifestu_bez_instalacji() {
        let dir = std::env::temp_dir().join(format!("jarvo-pulpit-brak-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let env = json!({"JARVO_ROOT": dir.to_string_lossy()});
        let err = program_z_manifestu("kdenlive", &env).unwrap_err().to_string();
        assert!(err.contains("brak instalacji natywnej"), "{err}");
    }

    #[test]
    fn dostepnosc_pulpitu_nie_zalezy_od_pythona_z_gi() {
        let dir = std::env::temp_dir().join(format!("jarvo-pulpit-gi-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let gi = dir.join("z-gi/lib/python3.13/site-packages/gi");
        fs::create_dir_all(&gi).unwrap();
        fs::write(gi.join("__init__.py"), "").unwrap();
        fs::create_dir_all(dir.join("bez-gi")).unwrap();
        fs::write(dir.join("bez-gi/pyvenv.cfg"), "include-system-site-packages = false\n").unwrap();
        let z = |venv: &str| {
            let python = dir.join(venv).join("bin/python3");
            let env = json!({"DISPLAY": ":0", "JARVO_HERMES_PYTHON": python.to_string_lossy()});
            dostepny(&gi.join("__init__.py").to_string_lossy(), &env)
        };
        let (z_gi, bez_gi) = (z("z-gi"), z("bez-gi"));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(z_gi, bez_gi);
    }

    #[test]
    fn pulpit_wymaga_wszystkich_bibliotek() {
        let spis = |nazwy: &[&str]| format!("glibc-ld.so.cache1.1\0{}\0", nazwy.join("\0")).into_bytes();
        assert!(ma_biblioteki(&spis(&[
            "libgdk-3.so.0",
            "/usr/lib64/libwnck-3.so.0",
            "libatspi.so.0"
        ])));
        assert!(!ma_biblioteki(&spis(&["libgdk-3.so.0", "libwnck-3.so.0"])));
    }
}
