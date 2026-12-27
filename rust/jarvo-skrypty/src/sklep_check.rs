//! Natywne wejście `jarvo skrypt sklep_check`: lista kontrolna przed wysłaniem aplikacji do App Store i Google Play.
//!
//! Logika punktów, odczyt AAB/IPA, raport i potwierdzenia są w `jarvo_narzedzia::profiles_sklep_check`.
//! Tutaj są natywne implementacje traitów zależności (profil zgodności, wyuczone kontrole, galeria pakietu),
//! wspólny moduł zgodności oraz wypisanie wyjścia i kodów wyjścia jak w oryginale.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use chrono::Local;
use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_build::yaml;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa as prawda, typ_pythona};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_narzedzia::profiles_pakiet::{self, BladZ};
use jarvo_narzedzia::profiles_sklep_check as rdzen;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;
use regex::Regex;
use serde_json::{Map, Value};

/// Katalog skryptów profilu `jarvo-mobile` (domyślnie z `JARVO_REPO`, potem obok programu albo w katalogu bieżącym).
pub(crate) fn katalog_profilu() -> PathBuf {
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(repo).join("profiles").join("jarvo-mobile").join("scripts");
        return system::pathlib(p.as_os_str());
    }
    let mut korzenie: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        korzenie.extend(exe.ancestors().skip(1).map(Path::to_path_buf));
    }
    if let Ok(cwd) = std::env::current_dir() {
        korzenie.extend(cwd.ancestors().map(Path::to_path_buf));
    }
    for korzen in korzenie {
        let p = korzen.join("profiles").join("jarvo-mobile").join("scripts");
        if p.is_dir() {
            return system::pathlib(p.as_os_str());
        }
    }
    system::pathlib(Path::new("profiles/jarvo-mobile/scripts").as_os_str())
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

/// Wspólny natywny profil zgodności aplikacji: stałe, wczytywanie YAML, ocena i raport.
pub(crate) mod zgodnosc {
    use super::*;

    pub(crate) const POWOD_MIN: i64 = 40;
    pub(crate) const WZOR_OGOLNIKI: &str = r"potrzebuje dost[eę]pu|requires access|needs access|\$\(PRODUCT_NAME\)|allow .* to access|w celu działania aplikacji|do działania aplikacji|aby aplikacja działała";

    static OGOLNIKI: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!("(?i){WZOR_OGOLNIKI}")).expect("poprawny wzór"));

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

    static UPRAWNIENIA: LazyLock<Value> = LazyLock::new(|| {
        serde_json::json!({
            "aparat": {
                "modul": "expo-camera", "wtyczka": "expo-camera", "prop": "cameraPermission",
                "ios": "NSCameraUsageDescription", "extra": {"recordAudioAndroid": false}
            },
            "zdjecia": {
                "modul": "expo-image-picker", "wtyczka": "expo-image-picker", "prop": "photosPermission",
                "ios": "NSPhotoLibraryUsageDescription", "extra": {}
            },
            "lokalizacja": {
                "modul": "expo-location", "wtyczka": "expo-location", "prop": "locationWhenInUsePermission",
                "ios": "NSLocationWhenInUseUsageDescription",
                "extra": {
                    "locationAlwaysAndWhenInUsePermission": false,
                    "locationAlwaysPermission": false,
                    "motionUsagePermission": false
                }
            },
            "lokalizacja-w-tle": {
                "modul": "expo-location", "wtyczka": "expo-location",
                "prop": "locationAlwaysAndWhenInUsePermission",
                "ios": "NSLocationAlwaysAndWhenInUseUsageDescription",
                "extra": {
                    "isAndroidBackgroundLocationEnabled": true,
                    "isIosBackgroundLocationEnabled": true,
                    "locationAlwaysPermission": false,
                    "motionUsagePermission": false
                },
                "odblokuj": ["android.permission.ACCESS_BACKGROUND_LOCATION"]
            },
            "powiadomienia": {
                "modul": "expo-notifications", "wtyczka": "expo-notifications",
                "prop": null, "ios": null, "extra": {}
            },
            "kontakty": {
                "modul": "expo-contacts", "wtyczka": "expo-contacts", "prop": "contactsPermission",
                "ios": "NSContactsUsageDescription", "extra": {}
            },
            "kalendarz": {
                "modul": "expo-calendar", "wtyczka": "expo-calendar", "prop": "calendarPermission",
                "ios": "NSCalendarsFullAccessUsageDescription", "extra": {"remindersPermission": false}
            },
            "mikrofon": {
                "modul": "expo-audio", "wtyczka": "expo-audio", "prop": "microphonePermission",
                "ios": "NSMicrophoneUsageDescription", "extra": {},
                "odblokuj": ["android.permission.RECORD_AUDIO"]
            },
            "biometria": {
                "modul": "expo-local-authentication", "wtyczka": "expo-local-authentication",
                "prop": "faceIDPermission", "ios": "NSFaceIDUsageDescription", "extra": {}
            },
            "sledzenie": {
                "modul": "expo-tracking-transparency", "wtyczka": "expo-tracking-transparency",
                "prop": "userTrackingPermission", "ios": "NSUserTrackingUsageDescription", "extra": {},
                "odblokuj": ["com.google.android.gms.permission.AD_ID"]
            }
        })
    });

    pub(crate) fn uprawnienia() -> Value {
        UPRAWNIENIA.clone()
    }

    pub(crate) fn zawsze_blokuj() -> &'static [&'static str] {
        &ZAWSZE_BLOKUJ
    }

    pub(crate) fn ogolniki(tekst: &str) -> bool {
        OGOLNIKI.is_match(tekst)
    }

    pub(crate) fn wczytaj(sciezka: &Path) -> Result<Value, Blad> {
        let tekst = przenosne::czytaj_tekst(sciezka, Kodowanie::Utf8, 10)?;
        let v = yaml::parsuj(&tekst).map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, e.komunikat))?;
        if prawda(&v) {
            Ok(v)
        } else {
            Ok(Value::Object(Map::new()))
        }
    }
}

fn blad_pakiet_do_tekst(e: BladZ<Blad>) -> String {
    match e {
        BladZ::Pakiet(b) => b.to_string(),
        BladZ::Indeks(t) => t,
        BladZ::Inny(b) => b.to_string(),
        BladZ::LimitCzasu { argv, limit_s } => {
            let lista = argv
                .iter()
                .map(|s| system::repr_napisu(s))
                .collect::<Vec<_>>()
                .join(", ");
            format!("Command '[{lista}]' timed out after {limit_s} seconds")
        }
    }
}

struct ZaleznosciNatywne {
    katalog: PathBuf,
}

impl ZaleznosciNatywne {
    fn nowy() -> Self {
        Self {
            katalog: katalog_profilu(),
        }
    }
}

impl rdzen::Zaleznosci for ZaleznosciNatywne {
    type Blad = Blad;

    fn zgodnosc_powod_min(&mut self) -> Result<i64, Blad> {
        Ok(zgodnosc::POWOD_MIN)
    }

    fn zgodnosc_ogolniki(&mut self, tekst: &str) -> Result<bool, Blad> {
        Ok(zgodnosc::ogolniki(tekst))
    }

    fn zgodnosc_uprawnienia(&mut self) -> Result<Value, Blad> {
        Ok(zgodnosc::uprawnienia())
    }

    fn zgodnosc_zawsze_blokuj(&mut self) -> Result<Vec<String>, Blad> {
        Ok(zgodnosc::zawsze_blokuj()
            .iter()
            .map(|s| (*s).to_owned())
            .collect())
    }

    fn zgodnosc_wczytaj(&mut self, p: &Path) -> Result<Value, Blad> {
        zgodnosc::wczytaj(p)
    }

    fn wyuczone(&mut self) -> Result<Result<Vec<Value>, String>, Blad> {
        let wynik = (|| -> Result<Vec<Value>, String> {
            let prace = if let Some(v) = std::env::var_os("JARVO_MOBILE_PRACE").filter(|v| !v.is_empty()) {
                PathBuf::from(v)
            } else if let Some(v) = std::env::var_os("JARVO_DATA_DIR").filter(|v| !v.is_empty()) {
                PathBuf::from(v).join("workspaces").join("jarvo-mobile")
            } else {
                std::env::current_dir().map_err(|e| e.to_string())?
            };
            let p = prace.join("_nauka").join("odrzucenia.yaml");
            if !p.exists() {
                return Ok(Vec::new());
            }
            let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10).map_err(|e| e.to_string())?;
            let v = yaml::parsuj(&tekst).map_err(|e| e.komunikat)?;
            let mapa = match v {
                Value::Object(m) => m,
                Value::Null => Map::new(),
                inne => {
                    return Err(format!(
                        "'{}' object has no attribute 'get'",
                        typ_pythona(&inne)
                    ));
                }
            };
            match mapa.get("kontrole") {
                None => Ok(Vec::new()),
                Some(v) => match v {
                    Value::Null => Ok(Vec::new()),
                    Value::Array(a) => Ok(a.clone()),
                    inne if !prawda(inne) => Ok(Vec::new()),
                    Value::Object(m) => Ok(m.keys().map(|k| Value::String(k.clone())).collect()),
                    Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
                    inne => Err(format!("'{}' object is not iterable", typ_pythona(inne))),
                },
            }
        })();
        Ok(wynik)
    }

    fn galeria(&mut self, kat: &Path) -> Result<Result<(), String>, Blad> {
        let mut pz = crate::pakiet::ZaleznosciNatywne;
        match profiles_pakiet::galeria::<Blad>(&mut pz, kat) {
            Ok(_) => Ok(Ok(())),
            Err(e) => Ok(Err(blad_pakiet_do_tekst(e))),
        }
    }

    fn teraz_minuty(&mut self) -> Result<String, Blad> {
        Ok(Local::now().format("%Y-%m-%d %H:%M").to_string())
    }

    fn katalog_profilu(&self) -> PathBuf {
        self.katalog.clone()
    }

    fn tekst_bledu(&self, e: &Blad) -> String {
        e.to_string()
    }

    fn klasa_bledu(&self, e: &Blad) -> String {
        nazwa_wyjatku_rdzenia(e)
    }

    fn lapany_blad(&self, e: &Blad) -> bool {
        match e {
            Blad::System { .. } | Blad::Utf8 { .. } | Blad::Json { .. } => true,
            Blad::Komunikat { rodzaj, .. } => matches!(
                *rodzaj,
                Rodzaj::Runtime
                    | Rodzaj::Python
                    | Rodzaj::BrakDomu
                    | Rodzaj::ZlaWartosc
                    | Rodzaj::System
                    | Rodzaj::BrakPliku
                    | Rodzaj::PlikIstnieje
                    | Rodzaj::Zajety
                    | Rodzaj::BadZip
                    | Rodzaj::Polaczenie
            ),
        }
    }

    fn lapany_w_punkcie(&self, e: &Blad) -> bool {
        if let Blad::System { zrodlo, .. } = e
            && zrodlo.kind() == io::ErrorKind::Interrupted {
                return false;
            }
        if let Blad::Komunikat { rodzaj, .. } = e
            && matches!(*rodzaj, Rodzaj::SystemExit | Rodzaj::WyjscieKod) {
                return false;
            }
        true
    }
}

struct WyjscieIO;

impl rdzen::Wyjscie<Blad> for WyjscieIO {
    fn wypisz(&mut self, tekst: &str) -> Result<(), Blad> {
        let mut out = io::stdout().lock();
        writeln!(out, "{tekst}").map_err(Blad::bez_sciezki)?;
        out.flush().map_err(Blad::bez_sciezki)?;
        Ok(())
    }

    fn blad(&mut self, tekst: &str) -> Result<(), Blad> {
        let mut err = io::stderr().lock();
        writeln!(err, "{tekst}").map_err(Blad::bez_sciezki)?;
        err.flush().map_err(Blad::bez_sciezki)?;
        Ok(())
    }
}

struct WyjscieCiche;

impl rdzen::Wyjscie<Blad> for WyjscieCiche {
    fn wypisz(&mut self, _tekst: &str) -> Result<(), Blad> {
        Ok(())
    }

    fn blad(&mut self, _tekst: &str) -> Result<(), Blad> {
        Ok(())
    }
}

fn uruchom_do<W: rdzen::Wyjscie<Blad>>(argv: &[String], wyjscie: &mut W) -> i32 {
    let czy_potwierdz = argv.first().map(String::as_str) == Some("potwierdz");
    let schemat = if czy_potwierdz {
        rdzen::schemat_potwierdz()
    } else {
        rdzen::schemat_argumentow("jarvo skrypt sklep_check")
    };
    let argumenty = if czy_potwierdz { &argv[1..] } else { argv };
    let pola = match parsuj_skrypt(&schemat, argumenty) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    let mut z = ZaleznosciNatywne::nowy();
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    let wynik = if czy_potwierdz {
        rdzen::uruchom_potwierdz(&pola, &mut z, wyjscie)
    } else {
        let opcje = rdzen::opcje_z_pol(&pola);
        rdzen::uruchom(&opcje, &mut z, &mut przerwanie, wyjscie)
    };
    match wynik {
        Ok(kod) => kod,
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::SystemExit,
            tekst,
        }) => {
            wypisz_stderr(&format!("{tekst}\n"));
            1
        }
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::WyjscieKod,
            tekst,
        }) => tekst.parse::<i32>().unwrap_or(1),
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}

/// Uruchamia `jarvo skrypt sklep_check` z argumentami bez nazwy programu (`sys.argv[1:]`).
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    let mut wyjscie = WyjscieIO;
    uruchom_do(argv, &mut wyjscie)
}

/// Uruchomienie bez wypisywania na strumienie (dla `jarvo skrypt wydanie status`, które czyta tylko `check.json`).
pub(crate) fn uruchom_cicho(argv: &[String]) -> i32 {
    let mut wyjscie = WyjscieCiche;
    uruchom_do(argv, &mut wyjscie)
}
