//! Natywne wejście skryptu `aplikacja.py` (profil `jarvo-mobile`).
//!
//! Logika, parser argumentów, paleta, kontrola i eksport są w `jarvo_rdzen::profiles_aplikacja`; tutaj
//! implementujemy jego cechę `Zaleznosci` na gotowych modułach rdzenia (`profiles_mobile_lib`, `profiles_paczki`
//! oraz port profilu zgodności z `zgodnosc.py`), bez PyO3 i bez wywoływania Pythona. Wypisujemy te same teksty
//! na stdout i stderr oraz zwracamy kod wyjścia jak `sys.exit(main())` w Pythonie.

use std::collections::{BTreeSet, HashMap};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_rdzen::fundament::json::{prawdziwa, repr_wartosci, tekst_pythona, typ_pythona};
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::profiles_aplikacja::{self as rdzen, BladAplikacji, WynikCli};
use jarvo_rdzen::profiles_aplikacja::Zaleznosci as _;
use jarvo_rdzen::profiles_mobile_lib;
use jarvo_rdzen::profiles_paczki::{
    self, Data as DataPaczki, Odpowiedz as OdpowiedzPaczki, WynikJson, WynikPobrania, WynikZewn,
};
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;
use jarvo_rdzen::{Blad, Rodzaj};

fn zrealizuj(p: &Path) -> PathBuf {
    match system::realpath(p.as_os_str()) {
        Ok(real) => system::pathlib(real.as_os_str()),
        Err(_) => system::pathlib(p.as_os_str()),
    }
}

/// Katalog skryptów profilu `jarvo-mobile` w kodzie Jarva (JARVO_REPO, katalog bieżący albo obok programu).
fn katalog_skryptow() -> PathBuf {
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(repo)
            .join("profiles")
            .join("jarvo-mobile")
            .join("scripts");
        if p.is_dir() {
            return zrealizuj(&p);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for korzen in cwd.ancestors() {
            let p = korzen
                .join("profiles")
                .join("jarvo-mobile")
                .join("scripts");
            if p.is_dir() {
                return zrealizuj(&p);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for korzen in exe.ancestors().skip(1) {
            let p = korzen
                .join("profiles")
                .join("jarvo-mobile")
                .join("scripts");
            if p.is_dir() {
                return zrealizuj(&p);
            }
        }
    }
    zrealizuj(Path::new("profiles/jarvo-mobile/scripts"))
}

struct ZaleznosciNatywne {
    tu: PathBuf,
    szablon: PathBuf,
    moduly: PathBuf,
    eas: String,
    doctor: String,
}

impl ZaleznosciNatywne {
    fn nowe() -> Self {
        let tu = katalog_skryptow();
        let profil = tu
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("profiles/jarvo-mobile"));
        let szablon = profil.join("templates").join("expo-jarvo");
        let moduly = profil.join("templates").join("moduly");
        let eas = profiles_mobile_lib::eas_cli();
        let doctor =
            std::env::var("JARVO_EXPO_DOCTOR").unwrap_or_else(|_| rdzen::DOCTOR_DOMYSLNE.to_owned());
        Self {
            tu,
            szablon,
            moduly,
            eas,
            doctor,
        }
    }
}

fn blad_z_aplikacji(blad: BladAplikacji) -> Blad {
    match blad {
        BladAplikacji::Rdzen(blad) => blad,
        BladAplikacji::Blad(tekst) => Blad::komunikat(Rodzaj::System, tekst),
        BladAplikacji::Timeout { cmd, timeout } => {
            Blad::komunikat(Rodzaj::System, format!("timeout {timeout} s: {}", cmd.join(" ")))
        }
        BladAplikacji::IndexError(tekst) => Blad::komunikat(Rodzaj::Indeks, tekst),
    }
}

struct PaczkiZaleznosci<'a> {
    z: &'a mut ZaleznosciNatywne,
}

impl profiles_paczki::Zaleznosci for PaczkiZaleznosci<'_> {
    fn szablon(&mut self) -> Result<PathBuf, Blad> {
        Ok(self.z.szablon())
    }

    fn czytaj_json(&mut self, p: &Path) -> Result<Value, Blad> {
        self.z.paczki_czytaj_json(p).map_err(blad_z_aplikacji)
    }

    fn moduly_zgodnosci(&mut self) -> Result<Vec<String>, Blad> {
        self.z.zgodnosc_moduly().map_err(blad_z_aplikacji)
    }

    fn dzis(&mut self) -> Result<DataPaczki, Blad> {
        self.z.zgodnosc_dzis().map_err(blad_z_aplikacji)
    }

    fn json_z(
        &mut self,
        url: &str,
        pamiec_h: f64,
        naglowki: Option<&[(&str, &str)]>,
    ) -> Result<WynikJson, Blad> {
        self.z.paczki_json_z(url, pamiec_h, naglowki).map_err(blad_z_aplikacji)
    }

    fn pobierz(
        &mut self,
        url: &str,
        pamiec_h: f64,
        naglowki: Option<&[(&str, &str)]>,
    ) -> Result<WynikPobrania, Blad> {
        self.z.paczki_pobierz(url, pamiec_h, naglowki).map_err(blad_z_aplikacji)
    }

    fn rejestr(
        &mut self,
        nazwa: &str,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, Blad> {
        profiles_paczki::rejestr(nazwa, self, przerwanie)
    }
}

fn opcje_http(pamiec_h: f64, naglowki: Option<&[(&str, &str)]>) -> profiles_mobile_lib::Opcje {
    let mut opcje = profiles_mobile_lib::Opcje {
        pamiec_h,
        ..profiles_mobile_lib::Opcje::default()
    };
    if let Some(pary) = naglowki {
        opcje.naglowki = pary
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
    }
    opcje
}

fn lapiety(blad: &Blad) -> Option<String> {
    match blad {
        Blad::Komunikat {
            rodzaj: Rodzaj::Polaczenie | Rodzaj::Blokada | Rodzaj::ZlaWartosc,
            tekst,
        } => Some(tekst.clone()),
        Blad::Json { .. } | Blad::Utf8 { .. } => Some(blad.to_string()),
        _ => None,
    }
}

fn wczytaj_yaml_plik(sciezka: &Path) -> Result<Value, Blad> {
    let tekst = przenosne::czytaj_tekst(sciezka, Kodowanie::Utf8, 10)?;
    let wartosc = yaml::wczytaj(&tekst).map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, e))?;
    if prawdziwa(&wartosc) {
        Ok(wartosc)
    } else {
        Ok(Value::Object(Map::new()))
    }
}

impl rdzen::Zaleznosci for ZaleznosciNatywne {
    fn tu(&self) -> PathBuf {
        self.tu.clone()
    }

    fn szablon(&self) -> PathBuf {
        self.szablon.clone()
    }

    fn moduly(&self) -> PathBuf {
        self.moduly.clone()
    }

    fn eas(&self) -> String {
        self.eas.clone()
    }

    fn doctor(&self) -> String {
        self.doctor.clone()
    }

    fn sys_executable(&mut self) -> Result<String, BladAplikacji> {
        Err(BladAplikacji::Blad(
            "podgląd w HQ wymaga scripts/jarvo_link.py; natywne wejście aplikacji nie uruchamia Pythona"
                .to_owned(),
        ))
    }

    fn env_zmienna(&mut self, nazwa: &str) -> Result<Option<String>, BladAplikacji> {
        Ok(std::env::var_os(nazwa).map(|v| v.to_string_lossy().into_owned()))
    }

    fn polecenie(&mut self, cmd: &[String]) -> Result<Vec<String>, BladAplikacji> {
        let os_name = if cfg!(windows) { "nt" } else { "posix" };
        match profiles_mobile_lib::polecenie(cmd, os_name) {
            Ok(wynik) => Ok(wynik),
            Err(profiles_mobile_lib::BladPolecenia::Wyjscie(tekst)) => {
                Err(BladAplikacji::Rdzen(Blad::komunikat(Rodzaj::SystemExit, tekst)))
            }
            Err(profiles_mobile_lib::BladPolecenia::Indeks(tekst)) => {
                Err(BladAplikacji::Rdzen(Blad::komunikat(Rodzaj::Indeks, tekst)))
            }
        }
    }

    fn env_procesu(&mut self) -> Result<Vec<(String, String)>, BladAplikacji> {
        Ok(std::env::vars_os()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.to_string_lossy().into_owned(),
                )
            })
            .collect())
    }

    fn zgodnosc_ocen(&mut self, zg: &Value) -> Result<Value, BladAplikacji> {
        zgodnosc::ocen(zg).map_err(BladAplikacji::Rdzen)
    }

    fn zgodnosc_wczytaj(&mut self, sciezka: &Path) -> Result<Value, BladAplikacji> {
        wczytaj_yaml_plik(sciezka).map_err(BladAplikacji::Rdzen)
    }

    fn zgodnosc_raport_md(&mut self, w: &Value) -> Result<String, BladAplikacji> {
        zgodnosc::raport_md(w).map_err(BladAplikacji::Rdzen)
    }

    fn wczytaj_yaml(&mut self, sciezka: &Path) -> Result<Value, BladAplikacji> {
        wczytaj_yaml_plik(sciezka).map_err(BladAplikacji::Rdzen)
    }

    fn modul_do_klucza(&mut self) -> Result<Vec<(String, String)>, BladAplikacji> {
        Ok(zgodnosc::modul_do_klucza())
    }

    fn zgodnosc_moduly(&mut self) -> Result<Vec<String>, BladAplikacji> {
        Ok(zgodnosc::moduly())
    }

    fn zgodnosc_dzis(&mut self) -> Result<DataPaczki, BladAplikacji> {
        let d = profiles_mobile_lib::dzis().map_err(BladAplikacji::Rdzen)?;
        Ok(DataPaczki {
            rok: d.rok,
            miesiac: d.miesiac,
            dzien: d.dzien,
        })
    }

    fn paczki_czytaj_json(&mut self, p: &Path) -> Result<Value, BladAplikacji> {
        Ok(profiles_mobile_lib::czytaj_json(p))
    }

    fn paczki_json_z(
        &mut self,
        url: &str,
        pamiec_h: f64,
        naglowki: Option<&[(&str, &str)]>,
    ) -> Result<WynikJson, BladAplikacji> {
        let opcje = opcje_http(pamiec_h, naglowki);
        let cache = profiles_mobile_lib::cache_path().map_err(BladAplikacji::Rdzen)?;
        let pauza = profiles_mobile_lib::pauza_s().map_err(BladAplikacji::Rdzen)?;
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        match profiles_mobile_lib::json_z(url, &opcje, &cache, pauza, &mut przerwanie) {
            Ok(wartosc) => Ok(WynikZewn::Ok(wartosc)),
            Err(blad) => match lapiety(&blad) {
                Some(tekst) => Ok(WynikZewn::Lapiety(tekst)),
                None => Err(BladAplikacji::Rdzen(blad)),
            },
        }
    }

    fn paczki_pobierz(
        &mut self,
        url: &str,
        pamiec_h: f64,
        naglowki: Option<&[(&str, &str)]>,
    ) -> Result<WynikPobrania, BladAplikacji> {
        let opcje = opcje_http(pamiec_h, naglowki);
        let cache = profiles_mobile_lib::cache_path().map_err(BladAplikacji::Rdzen)?;
        let pauza = profiles_mobile_lib::pauza_s().map_err(BladAplikacji::Rdzen)?;
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        match profiles_mobile_lib::pobierz(url, &opcje, &cache, pauza, &mut przerwanie) {
            Ok(odp) => Ok(WynikZewn::Ok(OdpowiedzPaczki {
                kod: odp.kod,
                tresc: odp.tresc,
            })),
            Err(blad) => match lapiety(&blad) {
                Some(tekst) => Ok(WynikZewn::Lapiety(tekst)),
                None => Err(BladAplikacji::Rdzen(blad)),
            },
        }
    }

    fn ikony(
        &mut self,
        kat: &Path,
        a: &Value,
        logo: Option<&Path>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Vec<String>, BladAplikacji> {
        let tu = self.tu.clone();
        rdzen::ikony(&tu, kat, a, logo, self, przerwanie)
    }

    fn ustaw(
        &mut self,
        kat: &Path,
        a: &Value,
        zg: &Value,
        logo: Option<&Path>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, BladAplikacji> {
        rdzen::ustaw(kat, a, zg, logo, self, przerwanie)
    }

    fn nowa(
        &mut self,
        kat: &Path,
        a: &Value,
        zg: &Value,
        logo: Option<&Path>,
        instaluj: bool,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, BladAplikacji> {
        rdzen::nowa(kat, a, zg, logo, instaluj, self, przerwanie)
    }

    fn sprawdz(
        &mut self,
        kat: &Path,
        siec: bool,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, BladAplikacji> {
        rdzen::sprawdz(kat, siec, self, przerwanie)
    }
}

// ------------------------------------------------------------------ profil zgodności (`zgodnosc.py`)

mod zgodnosc {
    use super::*;

    const POWOD_MIN: usize = 40;

    const LOGOWANIE: [&str; 6] = ["email", "telefon", "google", "facebook", "apple", "firmowe"];
    const PLATNOSCI: [&str; 5] = ["fizyczne", "uslugi", "cyfrowe", "subskrypcja", "napiwki"];
    const BRANZE: [&str; 6] = ["zwykla", "zdrowie", "finanse", "hazard", "leki", "inne-regulowane"];

    static OGOLNIKI: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)potrzebuje dost[eę]pu|requires access|needs access|\$\(PRODUCT_NAME\)|allow .* to access|w celu działania aplikacji|do działania aplikacji|aby aplikacja działała",
        )
        .expect("wzór ogólników")
    });

    struct Uprawnienie {
        nazwa: &'static str,
        modul: &'static str,
        wtyczka: &'static str,
        prop: Option<&'static str>,
        ios: Option<&'static str>,
        extra: &'static [(&'static str, bool)],
        odblokuj: &'static [&'static str],
    }

    const UPRAWNIENIA: &[Uprawnienie] = &[
        Uprawnienie {
            nazwa: "aparat",
            modul: "expo-camera",
            wtyczka: "expo-camera",
            prop: Some("cameraPermission"),
            ios: Some("NSCameraUsageDescription"),
            extra: &[("recordAudioAndroid", false)],
            odblokuj: &[],
        },
        Uprawnienie {
            nazwa: "zdjecia",
            modul: "expo-image-picker",
            wtyczka: "expo-image-picker",
            prop: Some("photosPermission"),
            ios: Some("NSPhotoLibraryUsageDescription"),
            extra: &[],
            odblokuj: &[],
        },
        Uprawnienie {
            nazwa: "lokalizacja",
            modul: "expo-location",
            wtyczka: "expo-location",
            prop: Some("locationWhenInUsePermission"),
            ios: Some("NSLocationWhenInUseUsageDescription"),
            extra: &[
                ("locationAlwaysAndWhenInUsePermission", false),
                ("locationAlwaysPermission", false),
                ("motionUsagePermission", false),
            ],
            odblokuj: &[],
        },
        Uprawnienie {
            nazwa: "lokalizacja-w-tle",
            modul: "expo-location",
            wtyczka: "expo-location",
            prop: Some("locationAlwaysAndWhenInUsePermission"),
            ios: Some("NSLocationAlwaysAndWhenInUseUsageDescription"),
            extra: &[
                ("isAndroidBackgroundLocationEnabled", true),
                ("isIosBackgroundLocationEnabled", true),
                ("locationAlwaysPermission", false),
                ("motionUsagePermission", false),
            ],
            odblokuj: &["android.permission.ACCESS_BACKGROUND_LOCATION"],
        },
        Uprawnienie {
            nazwa: "powiadomienia",
            modul: "expo-notifications",
            wtyczka: "expo-notifications",
            prop: None,
            ios: None,
            extra: &[],
            odblokuj: &[],
        },
        Uprawnienie {
            nazwa: "kontakty",
            modul: "expo-contacts",
            wtyczka: "expo-contacts",
            prop: Some("contactsPermission"),
            ios: Some("NSContactsUsageDescription"),
            extra: &[],
            odblokuj: &[],
        },
        Uprawnienie {
            nazwa: "kalendarz",
            modul: "expo-calendar",
            wtyczka: "expo-calendar",
            prop: Some("calendarPermission"),
            ios: Some("NSCalendarsFullAccessUsageDescription"),
            extra: &[("remindersPermission", false)],
            odblokuj: &[],
        },
        Uprawnienie {
            nazwa: "mikrofon",
            modul: "expo-audio",
            wtyczka: "expo-audio",
            prop: Some("microphonePermission"),
            ios: Some("NSMicrophoneUsageDescription"),
            extra: &[],
            odblokuj: &["android.permission.RECORD_AUDIO"],
        },
        Uprawnienie {
            nazwa: "biometria",
            modul: "expo-local-authentication",
            wtyczka: "expo-local-authentication",
            prop: Some("faceIDPermission"),
            ios: Some("NSFaceIDUsageDescription"),
            extra: &[],
            odblokuj: &[],
        },
        Uprawnienie {
            nazwa: "sledzenie",
            modul: "expo-tracking-transparency",
            wtyczka: "expo-tracking-transparency",
            prop: Some("userTrackingPermission"),
            ios: Some("NSUserTrackingUsageDescription"),
            extra: &[],
            odblokuj: &["com.google.android.gms.permission.AD_ID"],
        },
    ];

    const KLUCZE_OBCE: &[(&str, &[(&str, &str)])] = &[
        ("expo-camera", &[("microphonePermission", "mikrofon")]),
        (
            "expo-image-picker",
            &[
                ("cameraPermission", "aparat"),
                ("microphonePermission", "mikrofon"),
            ],
        ),
        (
            "expo-location",
            &[("locationWhenInUsePermission", "lokalizacja")],
        ),
    ];

    const ZAWSZE_BLOKUJ: [&str; 10] = [
        "android.permission.RECORD_AUDIO",
        "android.permission.SYSTEM_ALERT_WINDOW",
        "android.permission.READ_EXTERNAL_STORAGE",
        "android.permission.WRITE_EXTERNAL_STORAGE",
        "android.permission.ACCESS_BACKGROUND_LOCATION",
        "android.permission.READ_MEDIA_IMAGES",
        "android.permission.READ_MEDIA_VIDEO",
        "android.permission.READ_MEDIA_AUDIO",
        "android.permission.QUERY_ALL_PACKAGES",
        "com.google.android.gms.permission.AD_ID",
    ];

    fn uprawnienie(nazwa: &str) -> Option<&'static Uprawnienie> {
        UPRAWNIENIA.iter().find(|d| d.nazwa == nazwa)
    }

    fn pobierz<'a>(p: &'a Value, klucz: &str) -> Result<Option<&'a Value>, Blad> {
        match p {
            Value::Object(mapa) => Ok(mapa.get(klucz)),
            inne => Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
            )),
        }
    }

    fn lista_z_pola(
        p: &Value,
        klucz: &str,
        dozwolone: &[&str],
        bledy: &mut Vec<String>,
    ) -> Result<Vec<String>, Blad> {
        let v = pobierz(p, klucz)?;
        let elementy: Vec<Value> = match v {
            None => Vec::new(),
            Some(v) if !prawdziwa(v) => Vec::new(),
            Some(Value::String(s)) => vec![Value::String(s.clone())],
            Some(Value::Array(lista)) => lista.clone(),
            Some(Value::Object(mapa)) => mapa.keys().map(|k| Value::String(k.clone())).collect(),
            Some(inne) => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not iterable", typ_pythona(inne)),
                ));
            }
        };
        let mut zle: Vec<String> = Vec::new();
        let mut wynik: Vec<String> = Vec::new();
        for element in &elementy {
            match element {
                Value::String(s) if dozwolone.contains(&s.as_str()) => wynik.push(s.clone()),
                Value::Array(_) | Value::Object(_) => {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("unhashable type: '{}'", typ_pythona(element)),
                    ));
                }
                inne => zle.push(tekst_pythona(inne)),
            }
        }
        if !zle.is_empty() {
            let mut posortowane = dozwolone.to_vec();
            posortowane.sort_unstable();
            bledy.push(format!(
                "{klucz}: nieznane {} (dozwolone: {})",
                zle.join(", "),
                posortowane.join(", ")
            ));
        }
        Ok(wynik)
    }

    fn wym(
        lista: &mut Vec<Value>,
        id: &str,
        opis: &str,
        podstawa: &str,
        jak: &str,
        w_szablonie: bool,
    ) {
        let mut mapa = Map::new();
        mapa.insert("id".to_owned(), Value::String(id.to_owned()));
        mapa.insert("opis".to_owned(), Value::String(opis.to_owned()));
        mapa.insert("podstawa".to_owned(), Value::String(podstawa.to_owned()));
        mapa.insert("jak".to_owned(), Value::String(jak.to_owned()));
        mapa.insert("w_szablonie".to_owned(), Value::Bool(w_szablonie));
        lista.push(Value::Object(mapa));
    }

    fn props_wtyczki<'a>(wtyczki: &'a mut Map<String, Value>, nazwa: &str) -> &'a mut Map<String, Value> {
        let wpis = wtyczki
            .entry(nazwa.to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        if !matches!(wpis, Value::Object(_)) {
            *wpis = Value::Object(Map::new());
        }
        match wpis {
            Value::Object(mapa) => mapa,
            _ => unreachable!("wpis ustawiony na obiekt"),
        }
    }

    pub fn ocen(p: &Value) -> Result<Value, Blad> {
        let mut bledy: Vec<String> = Vec::new();
        let mut ostrz: Vec<String> = Vec::new();
        let logowanie = lista_z_pola(p, "logowanie", &LOGOWANIE, &mut bledy)?;
        let platnosci = lista_z_pola(p, "platnosci", &PLATNOSCI, &mut bledy)?;
        let nazwy_uprawnien: Vec<&str> = UPRAWNIENIA.iter().map(|d| d.nazwa).collect();
        let uprawnienia = lista_z_pola(p, "uprawnienia", &nazwy_uprawnien, &mut bledy)?;
        let branza = pobierz(p, "branza")?
            .cloned()
            .unwrap_or_else(|| Value::String("zwykla".to_owned()));
        let branza_ok = matches!(&branza, Value::String(s) if BRANZE.contains(&s.as_str()));
        if !branza_ok {
            bledy.push(format!("branza: nieznana {}", repr_wartosci(&branza)));
        }
        let mut powody: HashMap<String, String> = HashMap::new();
        if let Some(v) = pobierz(p, "powody")?.filter(|v| prawdziwa(*v)) {
            match v {
                Value::Object(mapa) => {
                    for (k, v) in mapa {
                        powody.insert(
                            k.clone(),
                            system::py_strip(&tekst_pythona(v)).to_owned(),
                        );
                    }
                }
                inne => {
                    return Err(Blad::komunikat(
                        Rodzaj::BrakAtrybutu,
                        format!("'{}' object has no attribute 'items'", typ_pythona(inne)),
                    ));
                }
            }
        }
        let konta = !logowanie.is_empty();
        let mut w: Vec<Value> = Vec::new();

        wym(
            &mut w,
            "prywatnosc",
            "polityka prywatności pod stałym adresem, link w aplikacji i w obu sklepach",
            "Apple 5.1.1(i), Google Play Data safety",
            "ekran Prywatność + `firma.prywatnosc_url`",
            true,
        );
        wym(
            &mut w,
            "kontakt",
            "kontakt i strona wsparcia z e-mailem albo telefonem",
            "App Review (Support URL)",
            "ekran Kontakt",
            true,
        );
        wym(
            &mut w,
            "stany",
            "żadnego pustego ani białego ekranu: ładowanie, pusto, błąd, brak sieci",
            "Apple 2.1, Google Play: niedziałająca aplikacja",
            "`Stan.tsx`, `BrakSieci.tsx`, `ErrorBoundary`",
            true,
        );
        wym(
            &mut w,
            "szyfrowanie",
            "deklaracja eksportu szyfrowania",
            "App Store Connect: export compliance",
            "`ios.config.usesNonExemptEncryption: false`",
            true,
        );
        wym(
            &mut w,
            "dsa",
            "status przedsiębiorcy DSA zweryfikowany w App Store Connect (dane kontaktowe widoczne w UE)",
            "Digital Services Act",
            "właściciel w App Store Connect",
            false,
        );
        if konta {
            wym(
                &mut w,
                "usuwanie-konta",
                "usuwanie konta w aplikacji (trwałe, nie dezaktywacja) i link do usuwania w sieci",
                "Apple 5.1.1(v), Google Play: usuwanie konta",
                "ekran Usuń konto + `lib/konto.ts` (JARVO-TODO do podłączenia) + `firma.usuwanie_konta_url` (strona robi Web)",
                true,
            );
            wym(
                &mut w,
                "konto-demo",
                "konto demo dla recenzentów (bez SMS i 2FA), działające w dniu recenzji",
                "Apple 2.1, Google Play: dane logowania",
                "`store.config.json` i Play Console (pakiet do sklepów)",
                false,
            );
            wym(
                &mut w,
                "bez-wymuszania",
                "funkcje niewymagające konta (katalog, informacje) dostępne bez logowania",
                "Apple 5.1.1(v)",
                "plan ekranów",
                false,
            );
        }
        let mut logowanie = logowanie;
        if (logowanie.iter().any(|x| x.as_str() == "google" || x.as_str() == "facebook"))
            && !logowanie.iter().any(|x| x.as_str() == "apple")
        {
            logowanie.push("apple".to_owned());
            wym(
                &mut w,
                "sign-in-with-apple",
                "logowanie przez Google lub Facebooka wymaga też Zaloguj się przez Apple na iOS",
                "Apple 4.8",
                "moduł `expo-apple-authentication` (dodany automatycznie)",
                false,
            );
        }
        if platnosci.iter().any(|x| x.as_str() == "cyfrowe" || x.as_str() == "subskrypcja") {
            wym(
                &mut w,
                "iap",
                "treści cyfrowe i subskrypcje tylko przez zakupy w aplikacji (Apple, Google)",
                "Apple 3.1.1, Google Play: płatności",
                "RevenueCat (`react-native-purchases`), build deweloperski: Expo Go tego nie obsłuży",
                false,
            );
            ostrz.push(
                "zakupy w aplikacji wymagają builda deweloperskiego (podgląd przez TestFlight albo APK, nie Expo Go)"
                    .to_owned(),
            );
        }
        if platnosci.iter().any(|x| x.as_str() == "fizyczne" || x.as_str() == "uslugi") {
            wym(
                &mut w,
                "platnosci-zewnetrzne",
                "towary fizyczne i usługi płatne poza systemem Apple (Stripe, Przelewy24, PayU, BLIK)",
                "Apple 3.1.3(e)",
                "Stripe PaymentSheet albo płatność na stronie otwarta w przeglądarce",
                false,
            );
        }
        if platnosci.iter().any(|x| x.as_str() == "napiwki") {
            ostrz.push(
                "napiwki dla twórców treści cyfrowych podlegają zakupom w aplikacji (Apple 3.1.1); napiwki za usługę fizyczną nie"
                    .to_owned(),
            );
        }
        let tresci = pobierz(p, "tresci_uzytkownikow")?.is_some_and(prawdziwa);
        if tresci {
            wym(
                &mut w,
                "ugc",
                "treści użytkowników: regulamin zaakceptowany przed publikacją, filtr, zgłaszanie, blokowanie, kontakt",
                "Apple 1.2, Google Play: treści użytkowników",
                "ekran regulaminu + przycisk „Zgłoś” i „Zablokuj” przy każdej treści",
                false,
            );
        }
        let ai = pobierz(p, "ai")?.is_some_and(prawdziwa);
        if ai {
            wym(
                &mut w,
                "ai",
                "zgoda przed wysłaniem danych do zewnętrznego AI i zgłaszanie obraźliwych odpowiedzi",
                "Apple 5.1.2(i), Google Play: treści generowane przez AI",
                "ekran zgody przy pierwszym użyciu + przycisk „Zgłoś odpowiedź”",
                false,
            );
        }
        if pobierz(p, "reklamy")?.is_some_and(prawdziwa) {
            wym(
                &mut w,
                "reklamy",
                "deklaracja reklam w Play Console; śledzenie tylko po zgodzie ATT",
                "Apple 5.1.2, Google Play: reklamy",
                "`sledzenie` w uprawnieniach, gdy SDK reklam śledzi",
                false,
            );
        }
        if pobierz(p, "dzieci")?.is_some_and(prawdziwa) {
            wym(
                &mut w,
                "dzieci",
                "aplikacja dla dzieci: bez zewnętrznej analityki i reklam, zasady Families i kategorii Dzieci",
                "Apple 1.3, 5.1.4; Google Play Families",
                "przegląd SDK przed dodaniem",
                false,
            );
            ostrz.push(
                "aplikacja dla dzieci: każde SDK analityczne i reklamowe sprawdzić pod kątem Families"
                    .to_owned(),
            );
        }
        if !matches!(&branza, Value::String(s) if s.as_str() == "zwykla") {
            wym(
                &mut w,
                "regulowana",
                "branża regulowana: wysyła podmiot prawny (konto organizacji), dokumenty w notatkach dla recenzenta",
                "Apple 5.6.2, App Review („Submitted by incorrect entity”)",
                "konto Apple jako organizacja",
                false,
            );
        }
        let konto_google = pobierz(p, "konto_google")?
            .cloned()
            .unwrap_or_else(|| Value::String("organizacja".to_owned()));
        if matches!(&konto_google, Value::String(s) if s.as_str() == "osobiste") {
            wym(
                &mut w,
                "test-zamkniety",
                "nowe konto osobiste Google: test zamknięty z ≥ 12 testerami przez 14 dni przed produkcją",
                "Google Play (answer 14151465)",
                "plan testerów od dnia pierwszego builda",
                false,
            );
        }
        let tablet = pobierz(p, "tablet")?.is_some_and(prawdziwa);
        if tablet {
            wym(
                &mut w,
                "ipad",
                "wersja na iPada: działające układy i zrzuty iPad 13″ (2064×2752)",
                "Apple 2.4.1, zrzuty App Store",
                "`tablet: true` w aplikacji",
                false,
            );
        }

        let mut paczki: Vec<String> = Vec::new();
        let mut wtyczki: Map<String, Value> = Map::new();
        let mut info_plist: Map<String, Value> = Map::new();
        let mut odblokuj: BTreeSet<String> = BTreeSet::new();
        for u in &uprawnienia {
            let d = uprawnienie(u).expect("uprawnienie z dozwolonych");
            let powod = powody.get(u).cloned().unwrap_or_default();
            if let Some(ios_key) = d.ios {
                if powod.is_empty() {
                    bledy.push(format!(
                        "uprawnienie {u}: brak powodu w `powody.{u}` (trafia do okna systemowego, po polsku)"
                    ));
                } else if powod.chars().count() < POWOD_MIN || OGOLNIKI.is_match(&powod) {
                    bledy.push(format!(
                        "uprawnienie {u}: powód ogólnikowy albo krótszy niż {POWOD_MIN} znaków (Apple 5.1.1(ii)): {}",
                        system::repr_napisu(&powod)
                    ));
                }
                info_plist.insert(ios_key.to_owned(), Value::String(powod.clone()));
            }
            if !paczki.iter().any(|p| p.as_str() == d.modul) {
                paczki.push(d.modul.to_owned());
            }
            let props = props_wtyczki(&mut wtyczki, d.wtyczka);
            if let Some(prop) = d.prop {
                props.insert(prop.to_owned(), Value::String(powod.clone()));
            }
            for &(k, v) in d.extra {
                if !props.get(k).is_some_and(prawdziwa) {
                    props.insert(k.to_owned(), Value::Bool(v));
                }
            }
            for &x in d.odblokuj {
                odblokuj.insert(x.to_owned());
            }
            wym(
                &mut w,
                &format!("uprawnienie-{u}"),
                &format!(
                    "uprawnienie {u}: prośba w momencie użycia, z wyjaśnieniem; odmowa nie blokuje aplikacji"
                ),
                "Apple 5.1.1, 5.1.2(i); Google Play: uprawnienia",
                &format!(
                    "`{}` + polski opis w `uprawnienia_ios` i `locales/pl.json`",
                    d.modul
                ),
                false,
            );
        }
        for (wt, klucze) in KLUCZE_OBCE {
            let Some(Value::Object(props)) = wtyczki.get_mut(*wt) else {
                continue;
            };
            for &(prop, u) in *klucze {
                if props.get(prop).is_some_and(prawdziwa) {
                    continue;
                }
                let wartosc = if uprawnienia.iter().any(|x| x.as_str() == u.as_str()) {
                    match powody.get(u) {
                        Some(p) if !p.is_empty() => Value::String(p.clone()),
                        _ => Value::Bool(false),
                    }
                } else {
                    Value::Bool(false)
                };
                props.insert(prop.to_owned(), wartosc);
            }
        }
        if uprawnienia.iter().any(|x| x.as_str() == "lokalizacja-w-tle") {
            let wartosc = powody
                .get("lokalizacja")
                .filter(|s| !s.is_empty())
                .cloned()
                .or_else(|| powody.get("lokalizacja-w-tle").cloned())
                .unwrap_or_default();
            if let Some(Value::Object(props)) = wtyczki.get_mut("expo-location") {
                props.insert(
                    "locationWhenInUsePermission".to_owned(),
                    Value::String(wartosc.clone()),
                );
            }
            info_plist
                .entry("NSLocationWhenInUseUsageDescription".to_owned())
                .or_insert(Value::String(wartosc));
            ostrz.push(
                "lokalizacja w tle: deklaracja w Play Console z filmem, mocne uzasadnienie dla Apple; zwykle wystarcza lokalizacja w użyciu"
                    .to_owned(),
            );
        }
        if uprawnienia.iter().any(|x| x.as_str() == "kontakty") {
            ostrz.push(
                "kontakty: Google Play od 2026 woli selektor kontaktów zamiast READ_CONTACTS; uzasadnij pełny dostęp"
                    .to_owned(),
            );
        }
        if logowanie.iter().any(|x| x.as_str() == "apple") {
            paczki.push("expo-apple-authentication".to_owned());
            wtyczki
                .entry("expo-apple-authentication".to_owned())
                .or_insert_with(|| Value::Object(Map::new()));
        }
        let blokuj: Vec<Value> = ZAWSZE_BLOKUJ
            .iter()
            .filter(|x| !odblokuj.contains(**x))
            .map(|x| Value::String((*x).to_owned()))
            .collect();

        let mut wtyczki_out: Vec<Value> = Vec::new();
        for (nazwa, props) in wtyczki {
            match props {
                Value::Object(mapa) if !mapa.is_empty() => {
                    wtyczki_out.push(Value::Array(vec![Value::String(nazwa), Value::Object(mapa)]));
                }
                _ => wtyczki_out.push(Value::String(nazwa)),
            }
        }

        let mut funkcje = Map::new();
        funkcje.insert("konta".to_owned(), Value::Bool(konta));
        funkcje.insert(
            "tresci_uzytkownikow".to_owned(),
            Value::Bool(tresci),
        );
        funkcje.insert("ai".to_owned(), Value::Bool(ai));
        let mut konfiguracja = Map::new();
        konfiguracja.insert("funkcje".to_owned(), Value::Object(funkcje));
        konfiguracja.insert("tablet".to_owned(), Value::Bool(tablet));
        konfiguracja.insert(
            "paczki".to_owned(),
            Value::Array(paczki.into_iter().map(Value::String).collect()),
        );
        konfiguracja.insert("wtyczki".to_owned(), Value::Array(wtyczki_out));
        konfiguracja.insert(
            "uprawnienia_ios".to_owned(),
            Value::Object(info_plist),
        );
        konfiguracja.insert(
            "zablokowane_uprawnienia_android".to_owned(),
            Value::Array(blokuj),
        );
        konfiguracja.insert(
            "logowanie".to_owned(),
            Value::Array(logowanie.into_iter().map(Value::String).collect()),
        );
        konfiguracja.insert(
            "platnosci".to_owned(),
            Value::Array(platnosci.into_iter().map(Value::String).collect()),
        );

        let mut wynik = Map::new();
        wynik.insert(
            "bledy".to_owned(),
            Value::Array(bledy.into_iter().map(Value::String).collect()),
        );
        wynik.insert(
            "ostrzezenia".to_owned(),
            Value::Array(ostrz.into_iter().map(Value::String).collect()),
        );
        wynik.insert("wymagania".to_owned(), Value::Array(w));
        wynik.insert("konfiguracja".to_owned(), Value::Object(konfiguracja));
        Ok(Value::Object(wynik))
    }

    fn pole<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
        match v {
            Value::Object(mapa) => mapa
                .get(klucz)
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz)),
            inne => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not subscriptable", typ_pythona(inne)),
            )),
        }
    }

    fn lista<'a>(v: &'a Value) -> Result<&'a [Value], Blad> {
        match v {
            Value::Array(lista) => Ok(lista),
            inne => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            )),
        }
    }

    pub fn raport_md(w: &Value) -> Result<String, Blad> {
        let mut l: Vec<String> = vec![
            "# Profil zgodności aplikacji".to_owned(),
            String::new(),
            "Wymagania sklepów wynikające z decyzji w planie. ✓ = szablon JARVO ma to od początku;".to_owned(),
            "• = do zrobienia w aplikacji albo w konsoli sklepu.".to_owned(),
            String::new(),
            "| | Wymaganie | Podstawa | Jak |".to_owned(),
            "|---|---|---|---|".to_owned(),
        ];
        for x in lista(pole(w, "wymagania")?)? {
            let znak = if prawdziwa(pole(x, "w_szablonie")?) {
                "✓"
            } else {
                "•"
            };
            l.push(format!(
                "| {znak} | {} | {} | {} |",
                tekst_pythona(pole(x, "opis")?),
                tekst_pythona(pole(x, "podstawa")?),
                tekst_pythona(pole(x, "jak")?)
            ));
        }
        let ostrzezenia = lista(pole(w, "ostrzezenia")?)?;
        if !ostrzezenia.is_empty() {
            l.push(String::new());
            l.push("## Uwaga".to_owned());
            for o in ostrzezenia {
                l.push(format!("- {}", tekst_pythona(o)));
            }
        }
        let bledy = lista(pole(w, "bledy")?)?;
        if !bledy.is_empty() {
            l.push(String::new());
            l.push("## Błędy profilu (do poprawy przed budową)".to_owned());
            for b in bledy {
                l.push(format!("- {}", tekst_pythona(b)));
            }
        }
        let k = pole(w, "konfiguracja")?;
        let konta = prawdziwa(pole(pole(k, "funkcje")?, "konta")?);
        let paczki = lista(pole(k, "paczki")?)?;
        let moduly: Vec<String> = paczki.iter().map(tekst_pythona).collect();
        let moduly_tekst = if moduly.is_empty() {
            "tylko szablon".to_owned()
        } else {
            moduly.join(", ")
        };
        let zablokowane = lista(pole(k, "zablokowane_uprawnienia_android")?)?;
        l.push(String::new());
        l.push("## Konfiguracja aplikacji".to_owned());
        l.push(String::new());
        l.push(format!("- konta: {}", if konta { "tak" } else { "nie" }));
        l.push(format!("- moduły: {moduly_tekst}"));
        l.push(format!(
            "- zablokowane uprawnienia Androida: {}",
            zablokowane.len()
        ));
        l.push(String::new());
        Ok(l.join("\n"))
    }

    pub fn modul_do_klucza() -> Vec<(String, String)> {
        let mut lista: Vec<(String, String)> = Vec::new();
        for d in UPRAWNIENIA {
            if let Some(ios) = d.ios {
                if let Some(pozycja) = lista.iter().position(|(m, _)| m.as_str() == d.modul) {
                    lista[pozycja].1 = ios.to_owned();
                } else {
                    lista.push((d.modul.to_owned(), ios.to_owned()));
                }
            }
        }
        lista
    }

    pub fn moduly() -> Vec<String> {
        UPRAWNIENIA.iter().map(|d| d.modul.to_owned()).collect()
    }
}

// ------------------------------------------------------------------ YAML (podzbiór PyYAML safe_load)

mod yaml {
    use serde_json::{Map, Number, Value};

    #[derive(Clone)]
    struct Linia {
        wciecie: usize,
        tekst: String,
    }

    fn czy_sekwencja(tekst: &str) -> bool {
        tekst == "-" || tekst.starts_with("- ") || tekst.starts_with("-\t")
    }

    fn bez_komentarza(s: &str) -> String {
        let znaki: Vec<char> = s.chars().collect();
        let mut wynik = String::new();
        let mut cytat: Option<char> = None;
        let mut i = 0usize;
        while i < znaki.len() {
            let c = znaki[i];
            if let Some(q) = cytat {
                wynik.push(c);
                if q == '"' && c == '\\' && i + 1 < znaki.len() {
                    wynik.push(znaki[i + 1]);
                    i += 2;
                    continue;
                }
                if q == '\'' && c == '\'' && i + 1 < znaki.len() && znaki[i + 1] == '\'' {
                    wynik.push('\'');
                    i += 2;
                    continue;
                }
                if c == q {
                    cytat = None;
                }
                i += 1;
                continue;
            }
            if c == '\'' || c == '"' {
                let poczatek = match i.checked_sub(1).and_then(|p| znaki.get(p)) {
                    None => true,
                    Some(p) => matches!(*p, ' ' | '\t' | ':' | ',' | '[' | '{' | '-' | '?'),
                };
                if poczatek {
                    cytat = Some(c);
                }
                wynik.push(c);
                i += 1;
                continue;
            }
            if c == '#' && (i == 0 || matches!(znaki[i - 1], ' ' | '\t')) {
                break;
            }
            wynik.push(c);
            i += 1;
        }
        wynik.trim_end_matches([' ', '\t']).to_owned()
    }

    fn hex_znak(znaki: &[char], i: &mut usize, ile: usize) -> Result<char, String> {
        let start = *i;
        let koniec = start + ile;
        if koniec > znaki.len() {
            return Err("zły zapis znaku w YAML".to_owned());
        }
        let tekst: String = znaki[start..koniec].iter().collect();
        let kod = u32::from_str_radix(&tekst, 16).map_err(|_| "zły zapis znaku w YAML".to_owned())?;
        *i = koniec;
        char::from_u32(kod).ok_or_else(|| "zły znak Unicode w YAML".to_owned())
    }

    fn parsuj_cudzyslow(znaki: &[char], start: usize) -> Result<(String, usize), String> {
        let q = *znaki.get(start).ok_or_else(|| "brak cudzysłowu YAML".to_owned())?;
        let mut i = start + 1;
        let mut wynik = String::new();
        while i < znaki.len() {
            let c = znaki[i];
            if q == '\'' {
                if c == '\'' {
                    if znaki.get(i + 1) == Some(&'\'') {
                        wynik.push('\'');
                        i += 2;
                        continue;
                    }
                    return Ok((wynik, i + 1));
                }
                wynik.push(c);
                i += 1;
                continue;
            }
            if c == '"' {
                return Ok((wynik, i + 1));
            }
            if c == '\\' {
                i += 1;
                let Some(&esc) = znaki.get(i) else {
                    return Err("niezamknięty napis YAML".to_owned());
                };
                match esc {
                    'x' => {
                        i += 1;
                        wynik.push(hex_znak(znaki, &mut i, 2)?);
                        continue;
                    }
                    'u' => {
                        i += 1;
                        wynik.push(hex_znak(znaki, &mut i, 4)?);
                        continue;
                    }
                    'U' => {
                        i += 1;
                        wynik.push(hex_znak(znaki, &mut i, 8)?);
                        continue;
                    }
                    'n' => wynik.push('\n'),
                    't' => wynik.push('\t'),
                    'r' => wynik.push('\r'),
                    '0' => wynik.push('\0'),
                    'a' => wynik.push('\x07'),
                    'b' => wynik.push('\x08'),
                    'v' => wynik.push('\x0b'),
                    'f' => wynik.push('\x0c'),
                    'e' => wynik.push('\x1b'),
                    '"' => wynik.push('"'),
                    '\\' => wynik.push('\\'),
                    '/' => wynik.push('/'),
                    ' ' => wynik.push(' '),
                    'N' => wynik.push('\u{85}'),
                    '_' => wynik.push('\u{a0}'),
                    'L' => wynik.push('\u{2028}'),
                    'P' => wynik.push('\u{2029}'),
                    inne => wynik.push(inne),
                }
                i += 1;
                continue;
            }
            wynik.push(c);
            i += 1;
        }
        Err("niezamknięty napis YAML".to_owned())
    }

    fn podziel_klucz(tresc: &str) -> Option<(String, String)> {
        let znaki: Vec<char> = tresc.chars().collect();
        if znaki.is_empty() {
            return None;
        }
        if znaki[0] == '\'' || znaki[0] == '"' {
            let (klucz, za) = parsuj_cudzyslow(&znaki, 0).ok()?;
            let mut i = za;
            while i < znaki.len() && matches!(znaki[i], ' ' | '\t') {
                i += 1;
            }
            if znaki.get(i) != Some(&':') {
                return None;
            }
            let reszta: String = znaki[i + 1..].iter().collect();
            return Some((
                klucz,
                reszta.trim_start_matches([' ', '\t']).to_owned(),
            ));
        }
        let mut i = 0usize;
        while i < znaki.len() {
            if znaki[i] == ':' {
                let nastepny = znaki.get(i + 1);
                if nastepny.is_none() || matches!(nastepny, Some(c) if *c == ' ' || *c == '\t') {
                    let klucz: String = znaki[..i].iter().collect();
                    let reszta: String = znaki[i + 1..].iter().collect();
                    return Some((
                        klucz.trim().to_owned(),
                        reszta.trim_start_matches([' ', '\t']).to_owned(),
                    ));
                }
            }
            i += 1;
        }
        None
    }

    fn parsuj_int(s: &str) -> Option<Number> {
        let (znak, reszta) = if let Some(r) = s.strip_prefix('-') {
            (-1i128, r)
        } else if let Some(r) = s.strip_prefix('+') {
            (1i128, r)
        } else {
            (1i128, s)
        };
        if reszta.is_empty() {
            return None;
        }
        let czysty = reszta.replace('_', "");
        let wynik: i128 = if let Some(r) = czysty.strip_prefix("0x").or_else(|| czysty.strip_prefix("0X")) {
            i128::from_str_radix(r, 16).ok()?
        } else if let Some(r) = czysty.strip_prefix("0o").or_else(|| czysty.strip_prefix("0O")) {
            i128::from_str_radix(r, 8).ok()?
        } else if let Some(r) = czysty.strip_prefix("0b").or_else(|| czysty.strip_prefix("0B")) {
            i128::from_str_radix(r, 2).ok()?
        } else {
            if !czysty.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            czysty.parse::<i128>().ok()?
        };
        let wartosc = wynik.checked_mul(znak)?;
        if let Ok(v) = i64::try_from(wartosc) {
            return Some(Number::from(v));
        }
        if let Ok(v) = u64::try_from(wartosc) {
            return Some(Number::from(v));
        }
        None
    }

    fn parsuj_float(s: &str) -> Option<f64> {
        let mala = s.to_ascii_lowercase();
        if mala == ".inf" || mala == "+.inf" {
            return Some(f64::INFINITY);
        }
        if mala == "-.inf" {
            return Some(f64::NEG_INFINITY);
        }
        if mala == ".nan" {
            return Some(f64::NAN);
        }
        if !s.contains('.') && !s.contains('e') && !s.contains('E') {
            return None;
        }
        let czysty = s.replace('_', "");
        let bez_znaku = czysty.trim_start_matches(['+', '-']);
        let mut czesci = bez_znaku.split(['e', 'E']);
        let mantysa = czesci.next()?;
        let wykladnik = czesci.next();
        if czesci.next().is_some() {
            return None;
        }
        if mantysa.is_empty() || mantysa.matches('.').count() > 1 {
            return None;
        }
        if !mantysa.chars().all(|c| c.is_ascii_digit() || c == '.') || mantysa == "." {
            return None;
        }
        if let Some(w) = wykladnik {
            let w = w.trim_start_matches(['+', '-']);
            if w.is_empty() || !w.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
        }
        czysty.parse::<f64>().ok()
    }

    fn parsuj_skalar(s: &str) -> Value {
        let s = s.trim();
        if s.is_empty() {
            return Value::Null;
        }
        match s {
            "~" | "null" | "Null" | "NULL" => return Value::Null,
            "true" | "True" | "TRUE" | "yes" | "Yes" | "YES" | "on" | "On" | "ON" => {
                return Value::Bool(true);
            }
            "false" | "False" | "FALSE" | "no" | "No" | "NO" | "off" | "Off" | "OFF" => {
                return Value::Bool(false);
            }
            _ => {}
        }
        if let Some(n) = parsuj_int(s) {
            return Value::Number(n);
        }
        if let Some(f) = parsuj_float(s) {
            if let Some(n) = Number::from_f64(f) {
                return Value::Number(n);
            }
        }
        Value::String(s.to_owned())
    }

    fn skip_ws(znaki: &[char], i: &mut usize) {
        while *i < znaki.len() && matches!(znaki[*i], ' ' | '\t' | '\n' | '\r') {
            *i += 1;
        }
    }

    fn parsuj_flow_klucz(znaki: &[char], i: &mut usize) -> Result<String, String> {
        skip_ws(znaki, i);
        match znaki.get(*i) {
            Some(&'\'') | Some(&'"') => {
                let (s, za) = parsuj_cudzyslow(znaki, *i)?;
                *i = za;
                Ok(s)
            }
            Some(_) => {
                let start = *i;
                while *i < znaki.len() && znaki[*i] != ':' {
                    if matches!(znaki[*i], ',' | '}' | ']') {
                        return Err("brak dwukropka w mapie YAML".to_owned());
                    }
                    *i += 1;
                }
                if *i >= znaki.len() {
                    return Err("brak dwukropka w mapie YAML".to_owned());
                }
                let klucz: String = znaki[start..*i].iter().collect();
                Ok(klucz.trim().to_owned())
            }
            None => Err("brak klucza w mapie YAML".to_owned()),
        }
    }

    fn parsuj_flow(znaki: &[char], i: &mut usize) -> Result<Value, String> {
        skip_ws(znaki, i);
        let Some(&c) = znaki.get(*i) else {
            return Err("brak wartości YAML".to_owned());
        };
        match c {
            '[' => {
                *i += 1;
                let mut lista = Vec::new();
                skip_ws(znaki, i);
                if znaki.get(*i) == Some(&']') {
                    *i += 1;
                    return Ok(Value::Array(lista));
                }
                loop {
                    lista.push(parsuj_flow(znaki, i)?);
                    skip_ws(znaki, i);
                    match znaki.get(*i) {
                        Some(&',') => {
                            *i += 1;
                            skip_ws(znaki, i);
                            if znaki.get(*i) == Some(&']') {
                                *i += 1;
                                break;
                            }
                        }
                        Some(&']') => {
                            *i += 1;
                            break;
                        }
                        _ => return Err("niezamknięta lista YAML".to_owned()),
                    }
                }
                Ok(Value::Array(lista))
            }
            '{' => {
                *i += 1;
                let mut mapa = Map::new();
                skip_ws(znaki, i);
                if znaki.get(*i) == Some(&'}') {
                    *i += 1;
                    return Ok(Value::Object(mapa));
                }
                loop {
                    skip_ws(znaki, i);
                    let klucz = parsuj_flow_klucz(znaki, i)?;
                    skip_ws(znaki, i);
                    if znaki.get(*i) != Some(&':') {
                        return Err("brak dwukropka w mapie YAML".to_owned());
                    }
                    *i += 1;
                    let wartosc = parsuj_flow(znaki, i)?;
                    mapa.insert(klucz, wartosc);
                    skip_ws(znaki, i);
                    match znaki.get(*i) {
                        Some(&',') => {
                            *i += 1;
                            skip_ws(znaki, i);
                            if znaki.get(*i) == Some(&'}') {
                                *i += 1;
                                break;
                            }
                        }
                        Some(&'}') => {
                            *i += 1;
                            break;
                        }
                        _ => return Err("niezamknięta mapa YAML".to_owned()),
                    }
                }
                Ok(Value::Object(mapa))
            }
            '\'' | '"' => {
                let (s, za) = parsuj_cudzyslow(znaki, *i)?;
                *i = za;
                Ok(Value::String(s))
            }
            _ => {
                let start = *i;
                while *i < znaki.len() && !matches!(znaki[*i], ',' | ']' | '}') {
                    *i += 1;
                }
                let tekst: String = znaki[start..*i].iter().collect();
                Ok(parsuj_skalar(tekst.trim()))
            }
        }
    }

    fn parsuj_wartosc_inline(tekst: &str) -> Result<Value, String> {
        let t = tekst.trim();
        if t.is_empty() {
            return Ok(Value::Null);
        }
        if t.starts_with('[') || t.starts_with('{') {
            let znaki: Vec<char> = t.chars().collect();
            let mut i = 0usize;
            let wartosc = parsuj_flow(&znaki, &mut i)?;
            skip_ws(&znaki, &mut i);
            if i < znaki.len() {
                return Err(format!("nadmiarowy tekst po wartości YAML: {t}"));
            }
            return Ok(wartosc);
        }
        if t.starts_with('\'') || t.starts_with('"') {
            let znaki: Vec<char> = t.chars().collect();
            let (s, za) = parsuj_cudzyslow(&znaki, 0)?;
            let reszta: String = znaki[za..].iter().collect();
            if !reszta.trim().is_empty() {
                return Err(format!("nadmiarowy tekst po napisie YAML: {t}"));
            }
            return Ok(Value::String(s));
        }
        Ok(parsuj_skalar(t))
    }

    fn parsuj_blok_skalarny(
        linie: &[Linia],
        idx: &mut usize,
        wciecie: usize,
        reszta: &str,
    ) -> Result<Value, String> {
        let styl = reszta.chars().next().unwrap_or('|');
        let mut chomp = None;
        for c in reszta.chars().skip(1) {
            if c == '-' || c == '+' {
                chomp = Some(c);
            }
        }
        let mut zebrane: Vec<(usize, String)> = Vec::new();
        while *idx < linie.len() && linie[*idx].wciecie > wciecie {
            zebrane.push((linie[*idx].wciecie, linie[*idx].tekst.clone()));
            *idx += 1;
        }
        if zebrane.is_empty() {
            return Ok(Value::String(String::new()));
        }
        let min = zebrane.iter().map(|(w, _)| *w).min().unwrap_or(wciecie + 1);
        let tresci: Vec<String> = zebrane
            .iter()
            .map(|(w, t)| format!("{}{}", " ".repeat(w - min), t))
            .collect();
        let mut tekst = if styl == '>' {
            tresci.join(" ")
        } else {
            tresci.join("\n")
        };
        match chomp {
            Some('-') => {}
            _ => tekst.push('\n'),
        }
        Ok(Value::String(tekst))
    }

    fn parsuj_mape(linie: &[Linia], idx: &mut usize, wciecie: usize) -> Result<Value, String> {
        let mut mapa = Map::new();
        while *idx < linie.len() {
            let linia = &linie[*idx];
            if linia.wciecie < wciecie {
                break;
            }
            if linia.wciecie > wciecie {
                return Err("nieoczekiwane wcięcie w mapie YAML".to_owned());
            }
            if czy_sekwencja(&linia.tekst) {
                break;
            }
            let (klucz, reszta) = podziel_klucz(&linia.tekst)
                .ok_or_else(|| format!("brak dwukropka w mapie YAML: {}", linia.tekst))?;
            *idx += 1;
            let wartosc = if reszta.is_empty() {
                if *idx < linie.len() {
                    let nast = &linie[*idx];
                    if nast.wciecie > wciecie {
                        let w = nast.wciecie;
                        parsuj_blok(linie, idx, w)?
                    } else if nast.wciecie == wciecie && czy_sekwencja(&nast.tekst) {
                        parsuj_blok(linie, idx, wciecie)?
                    } else {
                        Value::Null
                    }
                } else {
                    Value::Null
                }
            } else if reszta.starts_with('|') || reszta.starts_with('>') {
                parsuj_blok_skalarny(linie, idx, wciecie, &reszta)?
            } else {
                parsuj_wartosc_inline(&reszta)?
            };
            mapa.insert(klucz, wartosc);
        }
        Ok(Value::Object(mapa))
    }

    fn parsuj_liste(linie: &[Linia], idx: &mut usize, wciecie: usize) -> Result<Value, String> {
        let mut lista = Vec::new();
        while *idx < linie.len() {
            let linia = &linie[*idx];
            if linia.wciecie < wciecie {
                break;
            }
            if linia.wciecie > wciecie {
                return Err("nieoczekiwane wcięcie na liście YAML".to_owned());
            }
            if !czy_sekwencja(&linia.tekst) {
                break;
            }
            let tekst = linia.tekst.clone();
            let po_dash = &tekst[1..];
            let spacje = po_dash.len() - po_dash.trim_start_matches([' ', '\t']).len();
            let reszta = po_dash.trim_start_matches([' ', '\t']).to_owned();
            let child_indent = wciecie + 1 + spacje;
            *idx += 1;
            if reszta.is_empty() {
                if *idx < linie.len() && linie[*idx].wciecie > wciecie {
                    let w = linie[*idx].wciecie;
                    lista.push(parsuj_blok(linie, idx, w)?);
                } else {
                    lista.push(Value::Null);
                }
            } else if reszta.starts_with('[') || reszta.starts_with('{') {
                lista.push(parsuj_wartosc_inline(&reszta)?);
            } else if let Some((klucz, wart_tekst)) = podziel_klucz(&reszta) {
                let mut mapa = Map::new();
                let wartosc = if wart_tekst.is_empty() {
                    if *idx < linie.len() {
                        let nast = &linie[*idx];
                        if nast.wciecie > child_indent
                            || (nast.wciecie == child_indent && czy_sekwencja(&nast.tekst))
                        {
                            let w = nast.wciecie;
                            parsuj_blok(linie, idx, w)?
                        } else {
                            Value::Null
                        }
                    } else {
                        Value::Null
                    }
                } else {
                    parsuj_wartosc_inline(&wart_tekst)?
                };
                mapa.insert(klucz, wartosc);
                if *idx < linie.len()
                    && linie[*idx].wciecie == child_indent
                    && !czy_sekwencja(&linie[*idx].tekst)
                {
                    if let Value::Object(dodatkowe) = parsuj_mape(linie, idx, child_indent)? {
                        for (k, v) in dodatkowe {
                            mapa.insert(k, v);
                        }
                    }
                }
                lista.push(Value::Object(mapa));
            } else {
                lista.push(parsuj_wartosc_inline(&reszta)?);
            }
        }
        Ok(Value::Array(lista))
    }

    fn parsuj_blok(linie: &[Linia], idx: &mut usize, wciecie: usize) -> Result<Value, String> {
        if *idx >= linie.len() {
            return Ok(Value::Null);
        }
        if linie[*idx].wciecie < wciecie {
            return Ok(Value::Null);
        }
        let w = linie[*idx].wciecie;
        if czy_sekwencja(&linie[*idx].tekst) {
            parsuj_liste(linie, idx, w)
        } else {
            parsuj_mape(linie, idx, w)
        }
    }

    pub fn wczytaj(tekst: &str) -> Result<Value, String> {
        let tekst = tekst.strip_prefix('\u{feff}').unwrap_or(tekst);
        let mut linie = Vec::new();
        for surowa in tekst.split('\n') {
            let surowa = surowa.strip_suffix('\r').unwrap_or(surowa);
            let wciecie = surowa.bytes().take_while(|b| *b == b' ').count();
            let reszta = &surowa[wciecie..];
            let bez = bez_komentarza(reszta);
            let bez = bez.trim_end_matches([' ', '\t']);
            if bez.is_empty() {
                continue;
            }
            if bez == "---" && linie.is_empty() {
                continue;
            }
            if bez == "..." {
                break;
            }
            linie.push(Linia {
                wciecie,
                tekst: bez.to_owned(),
            });
        }
        if linie.is_empty() {
            return Ok(Value::Null);
        }
        let mut idx = 0usize;
        let w = linie[0].wciecie;
        parsuj_blok(&linie, &mut idx, w)
    }
}

// ------------------------------------------------------------------ wejście CLI

fn wypisz(blad: bool, tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    if blad {
        let stderr = io::stderr();
        let mut out = stderr.lock();
        let _ = out.write_all(tekst.as_bytes());
        let _ = out.flush();
    } else {
        let stdout = io::stdout();
        let mut out = stdout.lock();
        let _ = out.write_all(tekst.as_bytes());
        let _ = out.flush();
    }
}

fn wypisz_blad(blad: &BladAplikacji) {
    match blad {
        BladAplikacji::Rdzen(b) => match b {
            Blad::Komunikat {
                rodzaj: Rodzaj::SystemExit,
                tekst,
            } => {
                if !tekst.is_empty() {
                    wypisz(true, &format!("{tekst}\n"));
                }
            }
            _ => wypisz(
                true,
                &format!(
                    "Traceback (most recent call last):\n  {}: {b}\n",
                    nazwa_wyjatku_rdzenia(b)
                ),
            ),
        },
        BladAplikacji::Blad(tekst) => {
            wypisz(
                true,
                &format!("Traceback (most recent call last):\n  Blad: {tekst}\n"),
            );
        }
        BladAplikacji::IndexError(tekst) => {
            wypisz(
                true,
                &format!("Traceback (most recent call last):\n  IndexError: {tekst}\n"),
            );
        }
        BladAplikacji::Timeout { cmd, timeout } => {
            let lista = cmd
                .iter()
                .map(|s| system::repr_napisu(s))
                .collect::<Vec<_>>()
                .join(", ");
            wypisz(
                true,
                &format!(
                    "Traceback (most recent call last):\n  TimeoutExpired: Command '[{lista}]' timed out after {timeout} seconds\n"
                ),
            );
        }
    }
}

/// Uruchamia `aplikacja.py` z argumentami `argv` (bez nazwy skryptu); `prog` to `aplikacja.py`.
pub fn uruchom(argv: &[String]) -> i32 {
    let mut zaleznosci = ZaleznosciNatywne::nowe();
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main("aplikacja.py", argv, &mut zaleznosci, &mut przerwanie) {
        Ok(WynikCli::Kod {
            kod,
            wyjscie,
            bledy,
        }) => {
            wypisz(false, &wyjscie);
            wypisz(true, &bledy);
            kod
        }
        Ok(WynikCli::SystemExitKod {
            kod,
            wyjscie,
            bledy,
        }) => {
            wypisz(false, &wyjscie);
            wypisz(true, &bledy);
            kod
        }
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
