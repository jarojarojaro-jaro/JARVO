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
use jarvo_narzedzia::profiles_aplikacja::{self, BladAplikacji};
use jarvo_narzedzia::profiles_mobile_lib;
use jarvo_narzedzia::profiles_pakiet::{self, BladAdb, BladPolaczenia, BladZ};
use jarvo_narzedzia::profiles_sklep_check as rdzen;
use jarvo_narzedzia::profiles_urzadzenie::{self, AdbDane, BladUrzadzenia, Urzadzenie as _, WynikAdb};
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

fn blad_aplikacji_do_blad(e: BladAplikacji) -> Blad {
    match e {
        BladAplikacji::Blad(m) => Blad::komunikat(Rodzaj::System, m),
        BladAplikacji::Rdzen(b) => b,
        BladAplikacji::Timeout { cmd, timeout } => {
            let lista = cmd
                .iter()
                .map(|s| system::repr_napisu(s))
                .collect::<Vec<_>>()
                .join(", ");
            Blad::komunikat(
                Rodzaj::Timeout,
                format!("Command '[{lista}]' timed out after {timeout} seconds"),
            )
        }
        BladAplikacji::IndexError(m) => Blad::komunikat(Rodzaj::Indeks, m),
    }
}

fn blad_urzadzenia_do_blad(e: BladUrzadzenia) -> Blad {
    match e {
        BladUrzadzenia::Brak(m) => Blad::komunikat(Rodzaj::Runtime, m),
        BladUrzadzenia::Zmieniony(m) => Blad::komunikat(Rodzaj::Runtime, m),
        BladUrzadzenia::Runtime(m) => Blad::komunikat(Rodzaj::Runtime, m),
        BladUrzadzenia::ValueError(m) => Blad::komunikat(Rodzaj::ZlaWartosc, m),
        BladUrzadzenia::BrakKlucza(m) => Blad::komunikat(Rodzaj::BrakKlucza, m),
        BladUrzadzenia::Indeks(m) => Blad::komunikat(Rodzaj::Indeks, m),
        BladUrzadzenia::System(b) => b,
        BladUrzadzenia::Przerwanie(e) => Blad::bez_sciezki(e),
        BladUrzadzenia::Python => Blad::komunikat(Rodzaj::Python, "błąd wywołania Pythona"),
    }
}

fn blad_adb_z_urzadzenia(e: BladUrzadzenia) -> BladAdb<Blad> {
    match e {
        BladUrzadzenia::Runtime(m) => BladAdb::Runtime(m),
        inne => BladAdb::Inny(blad_urzadzenia_do_blad(inne)),
    }
}

fn blad_polaczenia_z_urzadzenia(e: BladUrzadzenia) -> BladPolaczenia<Blad> {
    match e {
        BladUrzadzenia::Brak(m) => BladPolaczenia::BrakUrzadzenia(m),
        inne => BladPolaczenia::Inny(blad_urzadzenia_do_blad(inne)),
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

struct SerwerNatywny(profiles_aplikacja::SerwerSpa);

impl profiles_pakiet::SerwerSpa<Blad> for SerwerNatywny {
    fn shutdown(&mut self) -> Result<(), Blad> {
        self.0.shutdown();
        Ok(())
    }
}

struct AdbNatywny {
    dane: AdbDane,
}

impl profiles_urzadzenie::Urzadzenie for AdbNatywny {
    fn sh(&mut self, polecenie: &str, timeout: i64) -> Result<String, BladUrzadzenia> {
        let args = vec!["shell".to_owned(), polecenie.to_owned()];
        match profiles_urzadzenie::run_adb(
            &self.dane,
            &args,
            timeout,
            false,
            &mut || -> io::Result<()> { Ok(()) },
        )? {
            WynikAdb::Tekst(s) => Ok(s),
            WynikAdb::Bajty(_) => Err(BladUrzadzenia::ValueError(
                "adb.run(binarnie=True) nie zwróciło bajtów".to_owned(),
            )),
        }
    }

    fn run(&mut self, args: &[String], timeout: i64, binarnie: bool) -> Result<WynikAdb, BladUrzadzenia> {
        profiles_urzadzenie::run_adb(
            &self.dane,
            args,
            timeout,
            binarnie,
            &mut || -> io::Result<()> { Ok(()) },
        )
    }

    fn polacz(&mut self) -> Result<(), BladUrzadzenia> {
        profiles_urzadzenie::przygotuj_polaczenie(&mut self.dane, &mut || -> io::Result<()> { Ok(()) })
    }

    fn serial(&mut self) -> Result<Option<String>, BladUrzadzenia> {
        Ok(self.dane.serial.clone())
    }

    fn korzen(&mut self) -> Result<Option<PathBuf>, BladUrzadzenia> {
        Ok(self.dane.korzen.clone())
    }

    fn plik_przywrocen(&mut self) -> Result<Option<PathBuf>, BladUrzadzenia> {
        Ok(self.dane.plik_przywrocen.clone())
    }

    fn zalegle(&mut self) -> Result<Vec<String>, BladUrzadzenia> {
        Ok(self.dane.zalegle.clone())
    }

    fn przywrocone_zalegle(&mut self) -> Result<Vec<String>, BladUrzadzenia> {
        Ok(self.dane.przywrocone_zalegle.clone())
    }
}

struct UrzadzenieNatywne {
    adb: Option<AdbNatywny>,
    test: String,
    wpisy: Vec<Value>,
}

impl profiles_pakiet::Urzadzenie<Blad> for UrzadzenieNatywne {
    fn nowy_adb(&mut self) -> Result<(), Blad> {
        let dane = AdbDane::nowy(None, None, None, None, profiles_urzadzenie::adb_natywny);
        self.adb = Some(AdbNatywny { dane });
        Ok(())
    }

    fn polacz(&mut self) -> Result<(), BladPolaczenia<Blad>> {
        let Some(adb) = self.adb.as_mut() else {
            return Err(BladPolaczenia::Inny(Blad::komunikat(
                Rodzaj::Runtime,
                "brak obiektu Adb",
            )));
        };
        if let Err(e) = adb.polacz() {
            return Err(blad_polaczenia_z_urzadzenia(e));
        }
        match profiles_urzadzenie::przywroc_zalegle(adb) {
            Ok((przywrocone, zalegle)) => {
                adb.dane.przywrocone_zalegle = przywrocone.clone();
                adb.dane.zalegle = zalegle.clone();
                if !przywrocone.is_empty() {
                    wypisz_stderr(&format!(
                        "Przywróciłem ustawienia telefonu zostawione przez przerwany test: {}.\n",
                        przywrocone.join(", ")
                    ));
                }
                if !zalegle.is_empty() {
                    wypisz_stderr(&format!(
                        "UWAGA: na telefonie zostały ustawienia zmienione przez przerwany test, których nie umiem teraz przywrócić: {}. Spróbuję przy następnym poleceniu (jarvo skrypt urzadzenie przywroc).\n",
                        zalegle.join(", ")
                    ));
                }
                Ok(())
            }
            Err(e) => Err(blad_polaczenia_z_urzadzenia(e)),
        }
    }

    fn sh(&mut self, polecenie: &str) -> Result<String, BladAdb<Blad>> {
        let Some(adb) = self.adb.as_mut() else {
            return Err(BladAdb::Inny(Blad::komunikat(Rodzaj::Runtime, "brak obiektu Adb")));
        };
        match adb.sh(polecenie, 60) {
            Ok(s) => Ok(s),
            Err(e) => Err(blad_adb_z_urzadzenia(e)),
        }
    }

    fn zmiany(&mut self, test: &str) -> Result<(), Blad> {
        self.test = test.to_owned();
        self.wpisy.clear();
        Ok(())
    }

    fn zmien(
        &mut self,
        ustawienie: &str,
        wartosc: &str,
        polecenia: &[String],
        sprawdz: bool,
    ) -> Result<(), BladAdb<Blad>> {
        let Some(adb) = self.adb.as_mut() else {
            return Err(BladAdb::Inny(Blad::komunikat(Rodzaj::Runtime, "brak obiektu Adb")));
        };
        match profiles_urzadzenie::zmien_wpis(
            adb,
            &mut self.wpisy,
            &self.test,
            ustawienie,
            wartosc,
            polecenia,
            sprawdz,
        ) {
            Ok(()) => Ok(()),
            Err(e) => Err(blad_adb_z_urzadzenia(e)),
        }
    }

    fn przywroc(&mut self) -> Result<Vec<String>, Blad> {
        let Some(adb) = self.adb.as_mut() else {
            return Err(Blad::komunikat(Rodzaj::Runtime, "brak obiektu Adb"));
        };
        profiles_urzadzenie::zmiany_przywroc(adb, &mut self.wpisy).map_err(blad_urzadzenia_do_blad)
    }

    fn urzadzenie_testowe(&mut self) -> Result<bool, BladAdb<Blad>> {
        let Some(adb) = self.adb.as_mut() else {
            return Err(BladAdb::Inny(Blad::komunikat(Rodzaj::Runtime, "brak obiektu Adb")));
        };
        let v = profiles_urzadzenie::urzadzenie_testowe(adb).map_err(blad_adb_z_urzadzenia)?;
        Ok(v.get("jednorazowe").map(prawda).unwrap_or(false))
    }

    fn odczytaj(&mut self, ustawienie: &str, jednorazowe: bool) -> Result<(Option<String>, bool), BladAdb<Blad>> {
        let Some(adb) = self.adb.as_mut() else {
            return Err(BladAdb::Inny(Blad::komunikat(Rodzaj::Runtime, "brak obiektu Adb")));
        };
        profiles_urzadzenie::odczytaj(adb, ustawienie, jednorazowe).map_err(blad_adb_z_urzadzenia)
    }

    fn zrzut(&mut self, plik: &Path) -> Result<PathBuf, BladAdb<Blad>> {
        let Some(adb) = self.adb.as_mut() else {
            return Err(BladAdb::Inny(Blad::komunikat(Rodzaj::Runtime, "brak obiektu Adb")));
        };
        profiles_urzadzenie::zrzut(adb, plik).map_err(blad_adb_z_urzadzenia)
    }

    fn czekaj_s(&mut self) -> Result<f64, Blad> {
        profiles_urzadzenie::czekaj_s_z_otoczenia()
    }
}

struct PakietZaleznosci {
    katalog: PathBuf,
}

impl profiles_pakiet::Zaleznosci<Blad> for PakietZaleznosci {
    fn katalog_skryptu(&mut self) -> Result<PathBuf, Blad> {
        Ok(self.katalog.clone())
    }

    fn ml_rok(&mut self) -> Result<i64, Blad> {
        let d = profiles_mobile_lib::dzis()?;
        Ok(i64::from(d.rok))
    }

    fn ml_zapisz(&mut self, sciezka: &Path, tresc: &str) -> Result<PathBuf, Blad> {
        profiles_mobile_lib::zapisz(sciezka, tresc)
    }

    fn ml_obraz(&mut self, sciezka: &Path) -> Result<(i64, i64), Blad> {
        let info = profiles_mobile_lib::obraz(sciezka)?;
        Ok((info.szer, info.wys))
    }

    fn aplikacja_paleta(&mut self, kolor: &str) -> Result<Value, Blad> {
        let pelna = profiles_aplikacja::paleta(kolor).map_err(blad_aplikacji_do_blad)?;
        pelna
            .get("jasny")
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "jasny"))
    }

    fn aplikacja_wczytaj_yaml(&mut self, sciezka: &Path) -> Result<Value, Blad> {
        zgodnosc::wczytaj(sciezka)
    }

    fn serwer_spa(
        &mut self,
        dist: &Path,
        prefiks: &str,
    ) -> Result<(Box<dyn profiles_pakiet::SerwerSpa<Blad>>, u16), Blad> {
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        let serwer = profiles_aplikacja::SerwerSpa::nowy(dist, prefiks, &mut przerwanie)
            .map_err(blad_aplikacji_do_blad)?;
        let port = serwer.port();
        Ok((Box::new(SerwerNatywny(serwer)), port))
    }

    fn urzadzenie(&mut self) -> Result<Box<dyn profiles_pakiet::Urzadzenie<Blad>>, Blad> {
        Ok(Box::new(UrzadzenieNatywne {
            adb: None,
            test: String::new(),
            wpisy: Vec::new(),
        }))
    }

    fn pisz(&mut self, tekst: &str, blad: bool) -> Result<(), Blad> {
        if blad {
            let mut err = io::stderr().lock();
            err.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
            err.flush().map_err(Blad::bez_sciezki)?;
        } else {
            let mut out = io::stdout().lock();
            out.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
            out.flush().map_err(Blad::bez_sciezki)?;
        }
        Ok(())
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
        let mut pz = PakietZaleznosci {
            katalog: self.katalog.clone(),
        };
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
