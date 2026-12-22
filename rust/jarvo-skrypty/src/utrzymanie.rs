//! Natywne wejście `utrzymanie.py`: stan, kalendarz, EAS Update i plan podniesienia Expo SDK.
//!
//! Logika jest w `jarvo_rdzen::profiles_utrzymanie`; tutaj są natywne implementacje traitów zależności
//! (mobile_lib, wydanie, aplikacja, audyt_mobilny) i wypisanie wyniku jak w oryginale.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{prawdziwa as prawda, tekst_pythona};
use jarvo_rdzen::fundament::sciezka::{rodzic_pathlib, zlacz_wiele};
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::profiles_aplikacja::{self, BladAplikacji};
use jarvo_rdzen::profiles_audyt_mobilny::{self, BladMobilny, Mobilne};
use jarvo_rdzen::profiles_mobile_lib;
use jarvo_rdzen::profiles_paczki::{Data as DataPaczki, Odpowiedz, WynikJson, WynikPobrania, WynikZewn};
use jarvo_rdzen::profiles_utrzymanie as rdzen;
use jarvo_rdzen::profiles_wydanie::{self, BladWydania};
use serde_json::Value;

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut out = io::stdout().lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn os_name() -> &'static str {
    if cfg!(windows) { "nt" } else { "posix" }
}

fn polecenie_mobile(argv: &[String]) -> Result<Vec<String>, Blad> {
    match profiles_mobile_lib::polecenie(argv, os_name()) {
        Ok(w) => Ok(w),
        Err(profiles_mobile_lib::BladPolecenia::Wyjscie(tekst)) => {
            Err(Blad::komunikat(Rodzaj::SystemExit, tekst))
        }
        Err(profiles_mobile_lib::BladPolecenia::Indeks(tekst)) => Err(Blad::komunikat(Rodzaj::Indeks, tekst)),
    }
}

fn env_procesu() -> Vec<(String, String)> {
    std::env::vars_os()
        .map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
        .collect()
}

fn blad_aplikacji_na_utrzymania(e: BladAplikacji) -> rdzen::BladUtrzymania {
    match e {
        BladAplikacji::Blad(m) => rdzen::BladUtrzymania::AplikacjaBlad(m),
        BladAplikacji::Rdzen(b) => rdzen::BladUtrzymania::Rdzen(b),
        BladAplikacji::Timeout { cmd, timeout } => rdzen::BladUtrzymania::Timeout {
            cmd,
            timeout: Value::Number(timeout.into()),
        },
        BladAplikacji::IndexError(m) => rdzen::BladUtrzymania::Rdzen(Blad::komunikat(Rodzaj::Indeks, m)),
    }
}

fn blad_wydania_na_utrzymania(e: BladWydania<rdzen::BladUtrzymania>) -> rdzen::BladUtrzymania {
    match e {
        BladWydania::Blad(m) => rdzen::BladUtrzymania::WydanieBlad(m),
        BladWydania::BrakKonta(m) => rdzen::BladUtrzymania::BrakKonta(m),
        BladWydania::Timeout { cmd, timeout } => rdzen::BladUtrzymania::Timeout {
            cmd,
            timeout: Value::Number(timeout.into()),
        },
        BladWydania::Http { url, kod, opis } => rdzen::BladUtrzymania::Rdzen(Blad::komunikat(
            Rodzaj::Runtime,
            format!("HTTP Error {kod}: {opis} ({url})"),
        )),
        BladWydania::Url { tekst } => rdzen::BladUtrzymania::Polaczenie(tekst),
        BladWydania::Rdzen(b) => rdzen::BladUtrzymania::Rdzen(b),
        BladWydania::Inny(e) => e,
    }
}

fn blad_mobilny_na_utrzymania(e: BladMobilny) -> rdzen::BladUtrzymania {
    match e {
        BladMobilny::Rdzen(b) => rdzen::BladUtrzymania::Rdzen(b),
        BladMobilny::Polaczenie(t) => rdzen::BladUtrzymania::Polaczenie(t),
        BladMobilny::Blokada(t) => rdzen::BladUtrzymania::Blokada(t),
        BladMobilny::Przerwanie(e) => rdzen::BladUtrzymania::Rdzen(Blad::bez_sciezki(e)),
        BladMobilny::Python => rdzen::BladUtrzymania::Python,
    }
}

fn data_mobilna(d: profiles_mobile_lib::Data) -> profiles_audyt_mobilny::Data {
    profiles_audyt_mobilny::Data {
        rok: d.rok,
        miesiac: d.miesiac,
        dzien: d.dzien,
    }
}

struct MobilneUtrzymanie;

impl Mobilne for MobilneUtrzymanie {
    fn pobierz(
        &self,
        url: &str,
        pamiec_h: Option<f64>,
        roboty: bool,
    ) -> Result<profiles_audyt_mobilny::Odpowiedz, BladMobilny> {
        let opcje = profiles_mobile_lib::Opcje {
            pamiec_h: pamiec_h.unwrap_or(6.0),
            timeout: 25,
            max_mb: 4,
            naglowki: Vec::new(),
            max_przekierowan: 5,
            roboty,
        };
        let cache = profiles_mobile_lib::cache_path().map_err(BladMobilny::Rdzen)?;
        let pauza = profiles_mobile_lib::pauza_s().map_err(BladMobilny::Rdzen)?;
        let mut sygnal = || -> io::Result<()> { Ok(()) };
        match profiles_mobile_lib::pobierz(url, &opcje, &cache, pauza, &mut sygnal) {
            Ok(o) => Ok(profiles_audyt_mobilny::Odpowiedz {
                kod: o.kod,
                tresc: o.tresc,
                url: o.url,
                typ: o.typ,
                przekierowania: o.przekierowania,
            }),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Polaczenie,
                tekst,
            }) => Err(BladMobilny::Polaczenie(tekst)),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Blokada,
                tekst,
            }) => Err(BladMobilny::Blokada(tekst)),
            Err(e) => Err(BladMobilny::Rdzen(e)),
        }
    }

    fn json_z(&self, url: &str, pamiec_h: Option<f64>) -> Result<Option<Value>, BladMobilny> {
        let opcje = profiles_mobile_lib::Opcje {
            pamiec_h: pamiec_h.unwrap_or(6.0),
            timeout: 25,
            max_mb: 4,
            naglowki: Vec::new(),
            max_przekierowan: 5,
            roboty: false,
        };
        let cache = profiles_mobile_lib::cache_path().map_err(BladMobilny::Rdzen)?;
        let pauza = profiles_mobile_lib::pauza_s().map_err(BladMobilny::Rdzen)?;
        let mut sygnal = || -> io::Result<()> { Ok(()) };
        match profiles_mobile_lib::json_z(url, &opcje, &cache, pauza, &mut sygnal) {
            Ok(v) => Ok(v.filter(|v| !v.is_null())),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Polaczenie,
                tekst,
            }) => Err(BladMobilny::Polaczenie(tekst)),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Blokada,
                tekst,
            }) => Err(BladMobilny::Blokada(tekst)),
            Err(e) => Err(BladMobilny::Rdzen(e)),
        }
    }

    fn domena(&self, url: &str) -> Result<String, BladMobilny> {
        Ok(profiles_mobile_lib::domena(url))
    }

    fn strona_glowna(&self, url: &str) -> Result<String, BladMobilny> {
        Ok(profiles_mobile_lib::strona_glowna(url))
    }

    fn data_pl(&self, tekst: &str) -> Result<Option<profiles_audyt_mobilny::Data>, BladMobilny> {
        Ok(profiles_mobile_lib::data_pl(tekst).map(data_mobilna))
    }

    fn data_iso(&self, wartosc: &Value) -> Result<Option<profiles_audyt_mobilny::Data>, BladMobilny> {
        if !prawda(wartosc) {
            return Ok(None);
        }
        let s = tekst_pythona(wartosc);
        Ok(profiles_mobile_lib::data_iso(&s).map(data_mobilna))
    }

    fn dni_temu(&self, d: Option<profiles_audyt_mobilny::Data>) -> Result<Option<i64>, BladMobilny> {
        let Some(d) = d else {
            return Ok(None);
        };
        let dzis = profiles_mobile_lib::dzis().map_err(BladMobilny::Rdzen)?;
        let data = profiles_mobile_lib::Data {
            rok: d.rok,
            miesiac: d.miesiac,
            dzien: d.dzien,
        };
        Ok(Some(profiles_mobile_lib::dni_temu(data, dzis)))
    }

    fn dzis_iso(&self) -> Result<String, BladMobilny> {
        let d = profiles_mobile_lib::dzis().map_err(BladMobilny::Rdzen)?;
        Ok(format!("{:04}-{:02}-{:02}", d.rok, d.miesiac, d.dzien))
    }

    fn md_komorka(&self, wartosc: &Value) -> Result<String, BladMobilny> {
        let tekst = if wartosc.is_null() {
            String::new()
        } else {
            tekst_pythona(wartosc)
        };
        Ok(profiles_mobile_lib::md_komorka(&tekst))
    }

    fn zapisz(&self, sciezka: &Path, tresc: &str) -> Result<(), BladMobilny> {
        profiles_mobile_lib::zapisz(sciezka, tresc)
            .map(|_| ())
            .map_err(BladMobilny::Rdzen)
    }

    fn podsumowanie(&self) -> Result<String, BladMobilny> {
        Ok(profiles_mobile_lib::podsumowanie())
    }

    fn waga(&self, status: &str) -> Result<i64, BladMobilny> {
        profiles_mobile_lib::WAGA
            .iter()
            .find(|(k, _)| *k == status)
            .map(|(_, v)| *v)
            .ok_or_else(|| BladMobilny::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, status.to_owned())))
    }

    fn znak(&self, status: &str) -> Result<String, BladMobilny> {
        profiles_mobile_lib::ZNAK
            .iter()
            .find(|(k, _)| *k == status)
            .map(|(_, v)| (*v).to_owned())
            .ok_or_else(|| BladMobilny::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, status.to_owned())))
    }
}

struct WydanieAdapter;

impl profiles_wydanie::Zaleznosci<rdzen::BladUtrzymania> for WydanieAdapter {
    fn eas_cli(&mut self) -> Result<String, rdzen::BladUtrzymania> {
        Ok(profiles_mobile_lib::eas_cli())
    }

    fn czytaj_json(&mut self, p: &Path) -> Result<Value, rdzen::BladUtrzymania> {
        Ok(profiles_mobile_lib::czytaj_json(p))
    }

    fn zapisz(&mut self, p: &Path, tresc: &str) -> Result<PathBuf, rdzen::BladUtrzymania> {
        profiles_mobile_lib::zapisz(p, tresc).map_err(rdzen::BladUtrzymania::Rdzen)
    }

    fn polecenie(&mut self, argv: &[String]) -> Result<Vec<String>, rdzen::BladUtrzymania> {
        polecenie_mobile(argv).map_err(rdzen::BladUtrzymania::Rdzen)
    }

    fn env_zmienna(&mut self, nazwa: &str) -> Result<Option<String>, rdzen::BladUtrzymania> {
        Ok(std::env::var(nazwa).ok())
    }

    fn env_procesu(&mut self) -> Result<Vec<(String, String)>, rdzen::BladUtrzymania> {
        Ok(env_procesu())
    }

    fn sklep_check_main(&mut self, args: &[String]) -> Result<i32, rdzen::BladUtrzymania> {
        Ok(crate::sklep_check::uruchom_cicho(args))
    }

    fn eas(
        &mut self,
        args: &[String],
        kat: &Path,
        timeout: i64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<profiles_wydanie::WynikProcesu, BladWydania<rdzen::BladUtrzymania>> {
        profiles_wydanie::eas_rdzen::<rdzen::BladUtrzymania>(args, kat, timeout, self, przerwanie)
    }

    fn pobierz(
        &mut self,
        url: &str,
        cel: &Path,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<PathBuf, BladWydania<rdzen::BladUtrzymania>> {
        profiles_wydanie::pobierz_rdzen(url, cel, przerwanie)
            .map_err(BladWydania::<rdzen::BladUtrzymania>::from)
    }

    fn bramki(
        &mut self,
        kat: &Path,
        etap: &str,
    ) -> Result<Vec<String>, BladWydania<rdzen::BladUtrzymania>> {
        profiles_wydanie::bramki_rdzen::<rdzen::BladUtrzymania>(kat, etap, self)
    }
}

struct AplikacjaZaleznosci;

impl profiles_aplikacja::Zaleznosci for AplikacjaZaleznosci {
    fn tu(&self) -> PathBuf {
        crate::sklep_check::katalog_profilu()
    }

    fn szablon(&self) -> PathBuf {
        let tu = crate::sklep_check::katalog_profilu();
        let rodzic = rodzic_pathlib(&tu);
        zlacz_wiele(&rodzic, &["templates", "expo-jarvo"])
    }

    fn moduly(&self) -> PathBuf {
        let tu = crate::sklep_check::katalog_profilu();
        let rodzic = rodzic_pathlib(&tu);
        zlacz_wiele(&rodzic, &["templates", "moduly"])
    }

    fn eas(&self) -> String {
        profiles_mobile_lib::eas_cli()
    }

    fn doctor(&self) -> String {
        std::env::var("JARVO_EXPO_DOCTOR").unwrap_or_else(|_| profiles_aplikacja::DOCTOR_DOMYSLNE.to_owned())
    }

    fn sys_executable(&mut self) -> Result<String, BladAplikacji> {
        std::env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(|e| BladAplikacji::Rdzen(Blad::bez_sciezki(e)))
    }

    fn env_zmienna(&mut self, nazwa: &str) -> Result<Option<String>, BladAplikacji> {
        Ok(std::env::var(nazwa).ok())
    }

    fn polecenie(&mut self, cmd: &[String]) -> Result<Vec<String>, BladAplikacji> {
        polecenie_mobile(cmd).map_err(BladAplikacji::Rdzen)
    }

    fn env_procesu(&mut self) -> Result<Vec<(String, String)>, BladAplikacji> {
        Ok(env_procesu())
    }

    fn zgodnosc_ocen(&mut self, zg: &Value) -> Result<Value, BladAplikacji> {
        crate::sklep_check::zgodnosc::ocen(zg).map_err(BladAplikacji::Rdzen)
    }

    fn zgodnosc_wczytaj(&mut self, sciezka: &Path) -> Result<Value, BladAplikacji> {
        crate::sklep_check::zgodnosc::wczytaj(sciezka).map_err(BladAplikacji::Rdzen)
    }

    fn zgodnosc_raport_md(&mut self, w: &Value) -> Result<String, BladAplikacji> {
        crate::sklep_check::zgodnosc::raport_md(w).map_err(BladAplikacji::Rdzen)
    }

    fn wczytaj_yaml(&mut self, sciezka: &Path) -> Result<Value, BladAplikacji> {
        self.zgodnosc_wczytaj(sciezka)
    }

    fn modul_do_klucza(&mut self) -> Result<Vec<(String, String)>, BladAplikacji> {
        Ok(crate::sklep_check::zgodnosc::modul_do_klucza())
    }

    fn zgodnosc_moduly(&mut self) -> Result<Vec<String>, BladAplikacji> {
        Ok(crate::sklep_check::zgodnosc::moduly())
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
        let opcje = profiles_mobile_lib::Opcje {
            pamiec_h,
            timeout: 25,
            max_mb: 4,
            naglowki: naglowki
                .map(|p| {
                    p.iter()
                        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                        .collect()
                })
                .unwrap_or_default(),
            max_przekierowan: 5,
            roboty: false,
        };
        let cache = profiles_mobile_lib::cache_path().map_err(BladAplikacji::Rdzen)?;
        let pauza = profiles_mobile_lib::pauza_s().map_err(BladAplikacji::Rdzen)?;
        let mut sygnal = || -> io::Result<()> { Ok(()) };
        match profiles_mobile_lib::json_z(url, &opcje, &cache, pauza, &mut sygnal) {
            Ok(v) => Ok(WynikZewn::Ok(v)),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Polaczenie | Rodzaj::Blokada | Rodzaj::ZlaWartosc,
                tekst,
            }) => Ok(WynikZewn::Lapiety(tekst)),
            Err(e) => Err(BladAplikacji::Rdzen(e)),
        }
    }

    fn paczki_pobierz(
        &mut self,
        url: &str,
        pamiec_h: f64,
        naglowki: Option<&[(&str, &str)]>,
    ) -> Result<WynikPobrania, BladAplikacji> {
        let opcje = profiles_mobile_lib::Opcje {
            pamiec_h,
            timeout: 25,
            max_mb: 4,
            naglowki: naglowki
                .map(|p| {
                    p.iter()
                        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                        .collect()
                })
                .unwrap_or_default(),
            max_przekierowan: 5,
            roboty: false,
        };
        let cache = profiles_mobile_lib::cache_path().map_err(BladAplikacji::Rdzen)?;
        let pauza = profiles_mobile_lib::pauza_s().map_err(BladAplikacji::Rdzen)?;
        let mut sygnal = || -> io::Result<()> { Ok(()) };
        match profiles_mobile_lib::pobierz(url, &opcje, &cache, pauza, &mut sygnal) {
            Ok(o) => Ok(WynikZewn::Ok(Odpowiedz {
                kod: o.kod,
                tresc: o.tresc,
            })),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Polaczenie | Rodzaj::Blokada | Rodzaj::ZlaWartosc,
                tekst,
            }) => Ok(WynikZewn::Lapiety(tekst)),
            Err(e) => Err(BladAplikacji::Rdzen(e)),
        }
    }

    fn ikony(
        &mut self,
        kat: &Path,
        a: &Value,
        logo: Option<&Path>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Vec<String>, BladAplikacji> {
        let tu = self.tu();
        profiles_aplikacja::ikony(&tu, kat, a, logo, self, przerwanie)
    }

    fn ustaw(
        &mut self,
        kat: &Path,
        a: &Value,
        zg: &Value,
        logo: Option<&Path>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, BladAplikacji> {
        profiles_aplikacja::ustaw(kat, a, zg, logo, self, przerwanie)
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
        profiles_aplikacja::nowa(kat, a, zg, logo, instaluj, self, przerwanie)
    }

    fn sprawdz(
        &mut self,
        kat: &Path,
        siec: bool,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, BladAplikacji> {
        profiles_aplikacja::sprawdz(kat, siec, self, przerwanie)
    }
}

struct ZaleznosciNatywne;

impl rdzen::Zaleznosci for ZaleznosciNatywne {
    fn app(&mut self, kat: &Path) -> Result<Value, rdzen::BladUtrzymania> {
        profiles_wydanie::app::<rdzen::BladUtrzymania>(kat, &mut WydanieAdapter)
            .map_err(blad_wydania_na_utrzymania)
    }

    fn czytaj_json(&mut self, p: &Path) -> Result<Value, rdzen::BladUtrzymania> {
        Ok(profiles_mobile_lib::czytaj_json(p))
    }

    fn polecenie(&mut self, argv: &[String]) -> Result<Vec<String>, rdzen::BladUtrzymania> {
        polecenie_mobile(argv).map_err(rdzen::BladUtrzymania::Rdzen)
    }

    fn dzis(&mut self) -> Result<rdzen::Data, rdzen::BladUtrzymania> {
        let d = profiles_mobile_lib::dzis().map_err(rdzen::BladUtrzymania::Rdzen)?;
        Ok(rdzen::Data {
            rok: d.rok,
            miesiac: d.miesiac,
            dzien: d.dzien,
        })
    }

    fn wyd(&mut self, kat: &Path) -> Result<PathBuf, rdzen::BladUtrzymania> {
        profiles_wydanie::wyd(kat).map_err(rdzen::BladUtrzymania::Rdzen)
    }

    fn zapisz(&mut self, p: &Path, tresc: &str) -> Result<PathBuf, rdzen::BladUtrzymania> {
        profiles_mobile_lib::zapisz(p, tresc).map_err(rdzen::BladUtrzymania::Rdzen)
    }

    fn ios_lookup(&mut self, klucz: &str) -> Result<Vec<Value>, rdzen::BladUtrzymania> {
        profiles_audyt_mobilny::ios_lookup(klucz, &MobilneUtrzymanie).map_err(blad_mobilny_na_utrzymania)
    }

    fn ios_opinie(&mut self, app_id: &str, ile: i64) -> Result<Value, rdzen::BladUtrzymania> {
        profiles_audyt_mobilny::ios_opinie(app_id, ile, &MobilneUtrzymanie)
            .map_err(blad_mobilny_na_utrzymania)
    }

    fn sprawdz_aplikacje(&mut self, kat: &Path, siec: bool) -> Result<Value, rdzen::BladUtrzymania> {
        let mut z = AplikacjaZaleznosci;
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        profiles_aplikacja::sprawdz(kat, siec, &mut z, &mut przerwanie)
            .map_err(blad_aplikacji_na_utrzymania)
    }

    fn jarvo_todo(&mut self, kat: &Path) -> Result<Vec<String>, rdzen::BladUtrzymania> {
        profiles_wydanie::jarvo_todo(kat).map_err(rdzen::BladUtrzymania::Rdzen)
    }

    fn zapisz_zgode(
        &mut self,
        kat: &Path,
        krok: &str,
        zgoda: &str,
        szczegoly: &Value,
    ) -> Result<Value, rdzen::BladUtrzymania> {
        profiles_wydanie::zapisz_zgode::<rdzen::BladUtrzymania>(
            kat,
            krok,
            zgoda,
            szczegoly,
            &mut WydanieAdapter,
        )
        .map_err(blad_wydania_na_utrzymania)
    }

    fn eas(
        &mut self,
        args: &[String],
        kat: &Path,
        timeout: i64,
    ) -> Result<rdzen::WynikProcesu, rdzen::BladUtrzymania> {
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        match profiles_wydanie::eas_rdzen::<rdzen::BladUtrzymania>(
            args,
            kat,
            timeout,
            &mut WydanieAdapter,
            &mut przerwanie,
        ) {
            Ok(w) => Ok(rdzen::WynikProcesu {
                returncode: w.returncode,
                stdout: w.stdout,
                stderr: w.stderr,
            }),
            Err(e) => Err(blad_wydania_na_utrzymania(e)),
        }
    }

    fn grupa_z_update(&mut self, wyjscie: &str) -> Result<String, rdzen::BladUtrzymania> {
        profiles_aplikacja::grupa_z_update(wyjscie).map_err(blad_aplikacji_na_utrzymania)
    }

    fn env_zmienna(&mut self, nazwa: &str) -> Result<Option<String>, rdzen::BladUtrzymania> {
        Ok(std::env::var(nazwa).ok())
    }

    fn sdk_z_npm(
        &mut self,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, rdzen::BladUtrzymania> {
        rdzen::sdk_z_npm(self, przerwanie)
    }

    fn runtime(
        &mut self,
        kat: &Path,
        platforma: &str,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<Value>, rdzen::BladUtrzymania> {
        rdzen::runtime(kat, platforma, self, przerwanie)
    }
}

fn wypisz_blad_utrzymania(blad: &rdzen::BladUtrzymania) -> i32 {
    match blad {
        rdzen::BladUtrzymania::Rdzen(Blad::Komunikat {
            rodzaj: Rodzaj::SystemExit,
            tekst,
        }) => {
            wypisz_stderr(&format!("{tekst}\n"));
            1
        }
        rdzen::BladUtrzymania::Rdzen(Blad::Komunikat {
            rodzaj: Rodzaj::WyjscieKod,
            tekst,
        }) => tekst.parse::<i32>().unwrap_or(1),
        rdzen::BladUtrzymania::Rdzen(b) => {
            wypisz_stderr(&format!(
                "Traceback (most recent call last):\n  {}: {b}\n",
                nazwa_wyjatku_rdzenia(b)
            ));
            1
        }
        rdzen::BladUtrzymania::AplikacjaBlad(m) => {
            wypisz_stderr(&format!("Traceback (most recent call last):\n  Blad: {m}\n"));
            1
        }
        rdzen::BladUtrzymania::Blokada(m) => {
            wypisz_stderr(&format!("Traceback (most recent call last):\n  Blokada: {m}\n"));
            1
        }
        rdzen::BladUtrzymania::Os(m) => {
            wypisz_stderr(&format!("Traceback (most recent call last):\n  OSError: {m}\n"));
            1
        }
        rdzen::BladUtrzymania::Wartosc(m) => {
            wypisz_stderr(&format!("Traceback (most recent call last):\n  ValueError: {m}\n"));
            1
        }
        rdzen::BladUtrzymania::Python => {
            wypisz_stderr("Traceback (most recent call last):\n  RuntimeError: błąd wywołania Pythona\n");
            1
        }
        rdzen::BladUtrzymania::WydanieBlad(e) => {
            wypisz_stderr(&format!("✗ {e}\n"));
            if e.contains("brak jarvo.app.json") { 2 } else { 1 }
        }
        rdzen::BladUtrzymania::BrakKonta(e) => {
            wypisz_stderr(&format!("✗ {e}\n"));
            3
        }
        rdzen::BladUtrzymania::Polaczenie(e) => {
            wypisz_stderr(&format!("✗ {e}\n"));
            1
        }
        rdzen::BladUtrzymania::Timeout { cmd, timeout } => {
            let blad = rdzen::BladUtrzymania::Timeout {
                cmd: cmd.clone(),
                timeout: timeout.clone(),
            };
            wypisz_stderr(&format!("✗ {blad}\n"));
            1
        }
    }
}

/// Uruchamia `utrzymanie.py` z argumentami bez nazwy programu (`sys.argv[1:]`).
pub fn uruchom(argv: &[String]) -> i32 {
    let mut z = ZaleznosciNatywne;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main("utrzymanie.py", argv, &mut z, &mut przerwanie) {
        Ok(rdzen::WynikCli::Kod { kod, wyjscie, bledy })
        | Ok(rdzen::WynikCli::SystemExitKod { kod, wyjscie, bledy }) => {
            wypisz_stdout(&wyjscie);
            wypisz_stderr(&bledy);
            kod
        }
        Err(blad) => wypisz_blad_utrzymania(&blad),
    }
}
