//! Natywne wejście `wydanie.py`: wydanie aplikacji od pakietu do recenzji
//! (`jarvo_narzedzia::profiles_wydanie`).
//!
//! Implementuje trait `profiles_wydanie::Zaleznosci` bez Pythona: `mobile_lib` z
//! `jarvo_narzedzia::profiles_mobile_lib`, listę kontrolną z `profiles_sklep_check` (z danymi
//! profilu zgodności i lekcjami odrzuceń), galerię z `profiles_pakiet` i pobieranie z fundamentu.
//! Wypisuje te same teksty na stdout i stderr oraz zwraca kod wyjścia jak oryginalny skrypt
//! (`prog` to `wydanie.py`).

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_narzedzia::profiles_mobile_lib as ml;
use jarvo_narzedzia::profiles_pakiet;
use jarvo_narzedzia::profiles_sklep_check as sklep;
use jarvo_narzedzia::profiles_wydanie as rdzen;
use regex::{Regex, RegexBuilder};
use serde_json::Value;

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut wyjscie = io::stdout().lock();
    let _ = wyjscie.write_all(tekst.as_bytes());
    let _ = wyjscie.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut bledy = io::stderr().lock();
    let _ = bledy.write_all(tekst.as_bytes());
    let _ = bledy.flush();
}

fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

fn wypisz_blad_wydania(blad: &rdzen::BladWydania<Blad>) {
    match blad {
        rdzen::BladWydania::Blad(tekst) => wypisz_stderr(&format!(
            "Traceback (most recent call last):\n  Blad: {tekst}\n"
        )),
        rdzen::BladWydania::BrakKonta(tekst) => wypisz_stderr(&format!(
            "Traceback (most recent call last):\n  BrakKonta: {tekst}\n"
        )),
        rdzen::BladWydania::Timeout { cmd, timeout } => wypisz_stderr(&format!(
            "Traceback (most recent call last):\n  TimeoutExpired: Command '{:?}' timed out after {} seconds\n",
            cmd, timeout
        )),
        rdzen::BladWydania::Http { url, kod, opis } => wypisz_stderr(&format!(
            "Traceback (most recent call last):\n  HTTPError: HTTP Error {kod}: {opis} ({url})\n"
        )),
        rdzen::BladWydania::Url { tekst } => wypisz_stderr(&format!(
            "Traceback (most recent call last):\n  URLError: {tekst}\n"
        )),
        rdzen::BladWydania::Rdzen(blad) => wypisz_blad(blad),
        rdzen::BladWydania::Inny(blad) => wypisz_blad(blad),
    }
}

fn klasa_bledu(blad: &Blad) -> String {
    match blad {
        Blad::System { zrodlo, .. } => match zrodlo.kind() {
            io::ErrorKind::NotFound => "FileNotFoundError",
            io::ErrorKind::PermissionDenied => "PermissionError",
            io::ErrorKind::AlreadyExists => "FileExistsError",
            io::ErrorKind::WouldBlock => "BlockingIOError",
            _ => "OSError",
        }
        .to_owned(),
        Blad::Komunikat { rodzaj, .. } => rodzaj.nazwa().to_owned(),
        Blad::Utf8 { .. } => "UnicodeDecodeError".to_owned(),
        Blad::Json { .. } => "JSONDecodeError".to_owned(),
    }
}

fn lapany_blad(blad: &Blad) -> bool {
    match blad {
        Blad::System { .. } | Blad::Json { .. } | Blad::Utf8 { .. } => true,
        Blad::Komunikat { rodzaj, .. } => matches!(
            rodzaj,
            Rodzaj::Runtime
                | Rodzaj::ZlaWartosc
                | Rodzaj::System
                | Rodzaj::BrakPliku
                | Rodzaj::PlikIstnieje
                | Rodzaj::Zajety
                | Rodzaj::BadZip
        ),
    }
}

static OGOLNIKI: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(
        r"potrzebuje dost[eę]pu|requires access|needs access|\$\(PRODUCT_NAME\)|allow .* to access|w celu działania aplikacji|do działania aplikacji|aby aplikacja działała",
    )
    .case_insensitive(true)
    .build()
    .expect("poprawny wzór ogólników")
});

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

fn uprawnienia_zgodnosci() -> Value {
    serde_json::json!({
        "aparat": {
            "modul": "expo-camera",
            "wtyczka": "expo-camera",
            "prop": "cameraPermission",
            "ios": "NSCameraUsageDescription",
            "extra": {"recordAudioAndroid": false}
        },
        "zdjecia": {
            "modul": "expo-image-picker",
            "wtyczka": "expo-image-picker",
            "prop": "photosPermission",
            "ios": "NSPhotoLibraryUsageDescription",
            "extra": {}
        },
        "lokalizacja": {
            "modul": "expo-location",
            "wtyczka": "expo-location",
            "prop": "locationWhenInUsePermission",
            "ios": "NSLocationWhenInUseUsageDescription",
            "extra": {
                "locationAlwaysAndWhenInUsePermission": false,
                "locationAlwaysPermission": false,
                "motionUsagePermission": false
            }
        },
        "lokalizacja-w-tle": {
            "modul": "expo-location",
            "wtyczka": "expo-location",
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
            "modul": "expo-notifications",
            "wtyczka": "expo-notifications",
            "prop": null,
            "ios": null,
            "extra": {}
        },
        "kontakty": {
            "modul": "expo-contacts",
            "wtyczka": "expo-contacts",
            "prop": "contactsPermission",
            "ios": "NSContactsUsageDescription",
            "extra": {}
        },
        "kalendarz": {
            "modul": "expo-calendar",
            "wtyczka": "expo-calendar",
            "prop": "calendarPermission",
            "ios": "NSCalendarsFullAccessUsageDescription",
            "extra": {"remindersPermission": false}
        },
        "mikrofon": {
            "modul": "expo-audio",
            "wtyczka": "expo-audio",
            "prop": "microphonePermission",
            "ios": "NSMicrophoneUsageDescription",
            "extra": {},
            "odblokuj": ["android.permission.RECORD_AUDIO"]
        },
        "biometria": {
            "modul": "expo-local-authentication",
            "wtyczka": "expo-local-authentication",
            "prop": "faceIDPermission",
            "ios": "NSFaceIDUsageDescription",
            "extra": {}
        },
        "sledzenie": {
            "modul": "expo-tracking-transparency",
            "wtyczka": "expo-tracking-transparency",
            "prop": "userTrackingPermission",
            "ios": "NSUserTrackingUsageDescription",
            "extra": {},
            "odblokuj": ["com.google.android.gms.permission.AD_ID"]
        }
    })
}

struct WyjscieCiche;

impl sklep::Wyjscie<Blad> for WyjscieCiche {
    fn wypisz(&mut self, _tekst: &str) -> Result<(), Blad> {
        Ok(())
    }

    fn blad(&mut self, _tekst: &str) -> Result<(), Blad> {
        Ok(())
    }
}

fn wczytaj_wyuczone() -> Result<Vec<Value>, String> {
    let korzen = if let Some(v) = std::env::var_os("JARVO_MOBILE_PRACE").filter(|v| !v.is_empty()) {
        PathBuf::from(v)
    } else if let Some(v) = std::env::var_os("JARVO_DATA_DIR").filter(|v| !v.is_empty()) {
        PathBuf::from(v).join("workspaces").join("jarvo-mobile")
    } else {
        std::env::current_dir().map_err(|e| e.to_string())?
    };
    let plik = korzen.join("_nauka").join("odrzucenia.yaml");
    if !plik.exists() {
        return Ok(Vec::new());
    }
    let wartosc = crate::pakiet::wczytaj_yaml(&plik).map_err(|e| e.to_string())?;
    match wartosc {
        Value::Null => Ok(Vec::new()),
        Value::Object(mapa) => match mapa.get("kontrole") {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(lista)) => Ok(lista.clone()),
            Some(_) => Ok(Vec::new()),
        },
        _ => Err("odrzucenia.yaml: oczekiwano mapy".to_owned()),
    }
}

struct SklepZaleznosci;

impl sklep::Zaleznosci for SklepZaleznosci {
    type Blad = Blad;

    fn zgodnosc_powod_min(&mut self) -> Result<i64, Blad> {
        Ok(40)
    }

    fn zgodnosc_ogolniki(&mut self, tekst: &str) -> Result<bool, Blad> {
        Ok(OGOLNIKI.is_match(tekst))
    }

    fn zgodnosc_uprawnienia(&mut self) -> Result<Value, Blad> {
        Ok(uprawnienia_zgodnosci())
    }

    fn zgodnosc_zawsze_blokuj(&mut self) -> Result<Vec<String>, Blad> {
        Ok(ZAWSZE_BLOKUJ.iter().map(|s| (*s).to_owned()).collect())
    }

    fn zgodnosc_wczytaj(&mut self, p: &Path) -> Result<Value, Blad> {
        crate::pakiet::wczytaj_yaml(p)
    }

    fn wyuczone(&mut self) -> Result<Result<Vec<Value>, String>, Blad> {
        Ok(wczytaj_wyuczone())
    }

    fn galeria(&mut self, kat: &Path) -> Result<Result<(), String>, Blad> {
        let mut z = crate::pakiet::ZaleznosciNatywne;
        match profiles_pakiet::galeria::<Blad>(&mut z, kat) {
            Ok(_) => Ok(Ok(())),
            Err(profiles_pakiet::BladZ::Pakiet(blad)) => Ok(Err(blad.to_string())),
            Err(profiles_pakiet::BladZ::Indeks(tekst)) => Ok(Err(tekst)),
            Err(profiles_pakiet::BladZ::LimitCzasu { argv, limit_s }) => Ok(Err(format!(
                "Command '{:?}' timed out after {} seconds",
                argv, limit_s
            ))),
            Err(profiles_pakiet::BladZ::Inny(blad)) => Ok(Err(blad.to_string())),
        }
    }

    fn teraz_minuty(&mut self) -> Result<String, Blad> {
        Ok(chrono::Local::now().format("%Y-%m-%d %H:%M").to_string())
    }

    fn katalog_profilu(&self) -> PathBuf {
        crate::pakiet::katalog_skryptow()
    }

    fn tekst_bledu(&self, e: &Blad) -> String {
        e.to_string()
    }

    fn klasa_bledu(&self, e: &Blad) -> String {
        klasa_bledu(e)
    }

    fn lapany_blad(&self, e: &Blad) -> bool {
        lapany_blad(e)
    }

    fn lapany_w_punkcie(&self, _e: &Blad) -> bool {
        true
    }
}

fn uruchom_sklep_check(args: &[String]) -> Result<i32, Blad> {
    let schemat = sklep::schemat_argumentow("sklep_check.py");
    let pola = match parsuj_skrypt(&schemat, args) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad),
    };
    let opcje = sklep::opcje_z_pol(&pola);
    let mut zaleznosci = SklepZaleznosci;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    let mut wyjscie = WyjscieCiche;
    sklep::uruchom(&opcje, &mut zaleznosci, &mut przerwanie, &mut wyjscie)
}

struct ZaleznosciNatywne;

impl rdzen::Zaleznosci<Blad> for ZaleznosciNatywne {
    fn eas_cli(&mut self) -> Result<String, Blad> {
        Ok(ml::eas_cli())
    }

    fn czytaj_json(&mut self, p: &Path) -> Result<Value, Blad> {
        Ok(ml::czytaj_json(p))
    }

    fn zapisz(&mut self, p: &Path, tresc: &str) -> Result<PathBuf, Blad> {
        ml::zapisz(p, tresc)
    }

    fn polecenie(&mut self, argv: &[String]) -> Result<Vec<String>, Blad> {
        let os_name = if cfg!(windows) { "nt" } else { "posix" };
        ml::polecenie(argv, os_name).map_err(|blad| match blad {
            ml::BladPolecenia::Wyjscie(tekst) => Blad::komunikat(Rodzaj::SystemExit, tekst),
            ml::BladPolecenia::Indeks(tekst) => Blad::komunikat(Rodzaj::Indeks, tekst),
        })
    }

    fn env_zmienna(&mut self, nazwa: &str) -> Result<Option<String>, Blad> {
        Ok(std::env::var_os(nazwa).map(|v| v.to_string_lossy().into_owned()))
    }

    fn env_procesu(&mut self) -> Result<Vec<(String, String)>, Blad> {
        Ok(std::env::vars_os()
            .map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
            .collect())
    }

    fn sklep_check_main(&mut self, args: &[String]) -> Result<i32, Blad> {
        uruchom_sklep_check(args)
    }

    fn eas(
        &mut self,
        args: &[String],
        kat: &Path,
        timeout: i64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<rdzen::WynikProcesu, rdzen::BladWydania<Blad>> {
        rdzen::eas_rdzen(args, kat, timeout, self, przerwanie)
    }

    fn pobierz(
        &mut self,
        url: &str,
        cel: &Path,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<PathBuf, rdzen::BladWydania<Blad>> {
        rdzen::pobierz_rdzen(url, cel, przerwanie).map_err(rdzen::BladWydania::<Blad>::from)
    }

    fn bramki(&mut self, kat: &Path, etap: &str) -> Result<Vec<String>, rdzen::BladWydania<Blad>> {
        rdzen::bramki_rdzen(kat, etap, self)
    }
}

/// Uruchamia `wydanie.py` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let mut zaleznosci = ZaleznosciNatywne;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main::<Blad>("wydanie.py", argv, &mut zaleznosci, &mut przerwanie) {
        Ok(rdzen::WynikMain::Kod { kod, wyjscie, bledy })
        | Ok(rdzen::WynikMain::SystemExit { kod, wyjscie, bledy }) => {
            wypisz_stdout(&wyjscie);
            wypisz_stderr(&bledy);
            kod
        }
        Err(blad) => {
            wypisz_blad_wydania(&blad);
            1
        }
    }
}
