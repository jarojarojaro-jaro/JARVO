//! Natywne wejście `jarvo skrypt aplikacja` (profil `jarvo-mobile`).
//!
//! Logika, parser argumentów, paleta, kontrola i eksport są w `jarvo_narzedzia::profiles_aplikacja`; tutaj
//! implementujemy jego cechę `Zaleznosci` na gotowych modułach rdzenia (`profiles_mobile_lib`, `profiles_paczki`
//! oraz port profilu zgodności z `jarvo skrypt zgodnosc`), bez PyO3 i bez wywoływania Pythona. Wypisujemy te same teksty
//! na stdout i stderr oraz zwracamy kod wyjścia jak `sys.exit(main())` w Pythonie.

use crate::ios_ci::{katalog_skryptow, wypisz};
use std::collections::{BTreeSet, HashMap};
use std::io::{self};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_build::yaml;
use jarvo_fundament::json::{prawdziwa, repr_wartosci, tekst_pythona, typ_pythona};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_narzedzia::profiles_aplikacja::{self as rdzen, BladAplikacji, WynikCli};
use jarvo_narzedzia::profiles_mobile_lib;
use jarvo_narzedzia::profiles_paczki::{
    Data as DataPaczki, Odpowiedz as OdpowiedzPaczki, WynikJson, WynikPobrania, WynikZewn,
};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;
use jarvo_fundament::{Blad, Rodzaj};

pub(crate) struct ZaleznosciNatywne {
    tu: PathBuf,
    szablon: PathBuf,
    moduly: PathBuf,
    eas: String,
    doctor: String,
}

impl ZaleznosciNatywne {
    pub(crate) fn nowe() -> Self {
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
    let wartosc = yaml::parsuj(&tekst).map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, e.komunikat))?;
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

    fn link_hq(
        &mut self,
        sciezka: &Path,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<String, BladAplikacji> {
        przerwanie().map_err(Blad::bez_sciezki)?;
        let teraz = chrono::Utc::now().timestamp_micros() as f64 / 1e6;
        crate::jarvo_link::link(sciezka, teraz)
            .map_err(|blad| BladAplikacji::Blad(format!("jarvo_link: ✗ {blad}")))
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

// ------------------------------------------------------------------ profil zgodności (`jarvo skrypt zgodnosc`)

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

    pub(crate) fn ocen(p: &Value) -> Result<Value, Blad> {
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
        if let Some(v) = pobierz(p, "powody")?.filter(|v| prawdziwa(v)) {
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
                let wartosc = if uprawnienia.iter().any(|x| x == u) {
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

    fn lista(v: &Value) -> Result<&[Value], Blad> {
        match v {
            Value::Array(lista) => Ok(lista),
            inne => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            )),
        }
    }

    pub(crate) fn raport_md(w: &Value) -> Result<String, Blad> {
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

    pub(crate) fn modul_do_klucza() -> Vec<(String, String)> {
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

    pub(crate) fn moduly() -> Vec<String> {
        UPRAWNIENIA.iter().map(|d| d.modul.to_owned()).collect()
    }
}

// ------------------------------------------------------------------ wejście CLI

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

/// Uruchamia `jarvo skrypt aplikacja` z argumentami `argv` (bez nazwy skryptu); `prog` to `jarvo skrypt aplikacja`.
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    let mut zaleznosci = ZaleznosciNatywne::nowe();
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main("jarvo skrypt aplikacja", argv, &mut zaleznosci, &mut przerwanie) {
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
