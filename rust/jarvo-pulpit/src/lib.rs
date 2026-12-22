//! Logika wtyczki `jarvo-pulpit` przeniesiona do Rusta (bez PyO3, bez uruchamiania Pythona).
//!
//! Wykorzystuje już istniejący `jarvo_logika_instalacji::przy_uzyciu` dla `program_z_manifestu`
//! oraz odwzorowuje prawdziwy warunek dostępności silnika `jarvo skrypt silnik` (`rust/jarvo-skrypty/src/silnik.rs`).

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::tekst_pythona;
use jarvo_fundament::otoczenie::Otoczenie;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::system;
use jarvo_logika_instalacji::instalator;
use jarvo_logika_instalacji::pobieracz;
use jarvo_logika_instalacji::przy_uzyciu::{self, BladOperacji, Sasiedzi};
use jarvo_logika_instalacji::venvy;
use serde_json::{Map, Value, json};

pub const NAZWA: &str = "jarvo-pulpit";
pub const BEZCZYNNOSC: f64 = 900.0;
pub const ZAJETE_S: f64 = 120.0;
pub const ZRZUTY: usize = 20;
pub const DZIALANIA: &[&str] = &[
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
pub const AKCJE: &[&str] = &[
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
pub const Z_MANIFESTU: &[&str] = &["kdenlive", "inkscape"];

pub fn schemat() -> Value {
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

pub fn czasy() -> Value {
    json!({"uruchom": 200.0, "czekaj": 75.0, "kroki": 400.0})
}

fn env_str(env: &Value, klucz: &str) -> String {
    env.get(klucz).and_then(Value::as_str).unwrap_or("").to_owned()
}

pub fn katalog_stanu(env: &Value) -> Result<PathBuf, Blad> {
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

pub fn kto(env: &Value) -> String {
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

fn teraz_epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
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
pub fn zajmij(klucz: &str, teraz: Option<f64>, env: &Value) -> Result<Option<String>, Blad> {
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

struct SasiedziPulpit;

impl Sasiedzi<BladOperacji> for SasiedziPulpit {
    fn zapisz_atomowo(&mut self, cel: &Path, tekst: &str) -> Result<(), BladOperacji> {
        przenosne::zapisz_atomowo(cel, tekst.as_bytes(), None, 20).map_err(BladOperacji::Rdzen)
    }

    fn ustawienia(&mut self) -> Result<Vec<String>, BladOperacji> {
        Ok(instalator::USTAWIENIA.iter().map(|s| (*s).to_owned()).collect())
    }

    #[allow(clippy::too_many_arguments)]
    fn zainstaluj_venv(
        &mut self,
        u: &Uklad,
        app: &Path,
        nazwa: &str,
        wpis: &Value,
        uv: &Path,
        python: &Path,
        log: &mut dyn FnMut(&str) -> Result<(), BladOperacji>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(Value, bool), BladOperacji> {
        venvy::zainstaluj::<BladOperacji>(u, app, nazwa, wpis, uv, python, log, przerwanie)
    }
}

/// Pełna ścieżka programu `nazwa` (Kdenlive, Inkscape) przez istniejący w Ruście `przy_uzyciu` (zero Pythona).
pub fn program_z_manifestu(nazwa: &str, env: &Value) -> Result<Vec<String>, Blad> {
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
    let mut sasiedzi = SasiedziPulpit;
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
    let wpis = przy_uzyciu::narzedzie::<BladOperacji, SasiedziPulpit>(
        &zadanie,
        &mut log,
        &mut wyjscie,
        &mut sasiedzi,
        &mut przerwanie,
    )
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
pub fn zapisz_zrzut(b64: &str, cache_dir: Option<&Path>, env: &Value) -> Option<String> {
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
pub fn wynik(odp: &Value, obraz_natywnie: bool, cache_dir: Option<&Path>, env: &Value) -> Value {
    let ok = odp.get("ok").is_some_and(jarvo_fundament::json::prawdziwa);
    if !ok {
        let odmowa = odp.get("odmowa").is_some_and(jarvo_fundament::json::prawdziwa);
        let pref = if odmowa { "ODMOWA: " } else { "BŁĄD pulpit: " };
        let blad = odp
            .get("blad")
            .filter(|v| jarvo_fundament::json::prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_else(|| "nieznany błąd".to_owned());
        return Value::String(format!("{pref}{blad}"));
    }
    let mut tekst = odp
        .get("tekst")
        .filter(|v| jarvo_fundament::json::prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_else(|| "ok".to_owned());
    let b64 = odp
        .get("obraz")
        .filter(|v| jarvo_fundament::json::prawdziwa(v))
        .and_then(Value::as_str);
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

fn katalog_ma_gi(katalog: &Path) -> bool {
    for pod in ["lib", "lib64"] {
        let Ok(wpisy) = fs::read_dir(katalog.join(pod)) else {
            continue;
        };
        for wpis in wpisy.flatten() {
            let baza = wpis.path();
            for pakiet in ["site-packages", "dist-packages"] {
                if baza.join(pakiet).join("gi").join("__init__.py").is_file() {
                    return true;
                }
            }
        }
    }
    false
}

/// Dokładny warunek `gi_dostepne()` z `rust/jarvo-skrypty/src/silnik.rs`.
pub fn gi_dostepne(env: &Value) -> bool {
    let mut system = true;
    let py = env_str(env, "JARVO_HERMES_PYTHON");
    if !py.is_empty() {
        let sciezka = PathBuf::from(py);
        if let Some(korzen) = sciezka.parent().and_then(Path::parent) {
            if katalog_ma_gi(korzen) {
                return true;
            }
            let cfg = korzen.join("pyvenv.cfg");
            system = if cfg.is_file() {
                fs::read_to_string(&cfg).is_ok_and(|tresc| {
                    tresc.lines().any(|linia| {
                        let mut czesci = linia.splitn(2, '=');
                        matches!(
                            (czesci.next().map(str::trim), czesci.next().map(str::trim)),
                            (Some("include-system-site-packages"), Some("true"))
                        )
                    })
                })
            } else {
                true
            };
        }
    }
    if system {
        for baza in ["/usr/lib", "/usr/local/lib"] {
            if let Ok(wpisy) = fs::read_dir(baza) {
                for wpis in wpisy.flatten() {
                    if !wpis.file_name().to_string_lossy().starts_with("python3") {
                        continue;
                    }
                    for pakiet in ["dist-packages", "site-packages"] {
                        if wpis.path().join(pakiet).join("gi").join("__init__.py").is_file() {
                            return true;
                        }
                    }
                }
            }
        }
    }
    false
}

/// Prawdziwy warunek dostępności nowego silnika `jarvo skrypt silnik` (bez dotykania ekranu `:0`,
/// bez wymagania `/usr/bin/python3` ani `silnik.py`).
pub fn dostepny(binarka: &str, env: &Value) -> bool {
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
    gi_dostepne(env)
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
        })),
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
        for _ in 0..23 {
            let _ = zapisz_zrzut(&b64, Some(&cache), &env);
        }
        let pliki: Vec<_> = fs::read_dir(&cache).unwrap().flatten().collect();
        assert_eq!(pliki.len(), ZRZUTY);

        let w = wynik(
            &json!({"ok": true, "tekst": "lista", "obraz": b64, "szer": 1280, "wys": 720}),
            true,
            Some(&cache),
            &env,
        );
        assert_eq!(w["_multimodal"], true);
        assert_eq!(w["meta"]["szer"], 1280);
        assert!(w["text_summary"].as_str().unwrap().contains("zrzut: "));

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
    fn program_z_manifestu_bez_instalacji() {
        let dir = std::env::temp_dir().join(format!("jarvo-pulpit-brak-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let env = json!({"JARVO_ROOT": dir.to_string_lossy()});
        let err = program_z_manifestu("kdenlive", &env).unwrap_err().to_string();
        assert!(err.contains("brak instalacji natywnej"), "{err}");
    }
}
