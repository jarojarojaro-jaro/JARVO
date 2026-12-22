//! Zależności aktualizacji w Ruście: system, pliki, procesy, HTTP, kanał nadzorcy, autostart, agenci,
//! magazyn klucza GitHuba i instalator nowej wersji (`jarvo_instalacja::instaluj`).

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

use jarvo_rdzen::aktualizacja::{
    self as rdzen, BladAkt, BladHttp, Kontekst, MagazynFn, Otoczenie, Proces, Przerwanie, WspolneRef, Wywolanie,
    ZadanieHttp, Zaleznosci, Zaplecze,
};
use jarvo_rdzen::fundament::json::{prawdziwa, tekst_pythona};
use jarvo_rdzen::fundament::sciezka::tekst_sciezki;
use jarvo_rdzen::fundament::{self, proces};
use jarvo_rdzen::instalator;
use jarvo_rdzen::odinstalowanie as rdzen_od;
use jarvo_rdzen::sciezki::{self, Uklad};
use jarvo_rdzen::{Blad, Rodzaj};
use jarvo_rdzen::{agenci, autostart, cli, nadzorca, pobieracz, przenosne, srodowisko, system, venvy, zmiany_hosta};

use crate::otoczenie::{blad_i_do_akt, uruchom_w_tle_natywne};
use crate::sygnaly;

/// Rejestr HKCU dla `zmiany_hosta` i autostartu (tylko Windows; poza nim metody nie są wołane).
#[derive(Debug, Clone, Copy)]
struct RejestrNatywny;

impl<E: From<Blad>> zmiany_hosta::Rejestr<E> for RejestrNatywny {
    fn czytaj(&self, klucz: &str, nazwa: &str) -> Result<Option<(String, i64)>, E> {
        zmiany_hosta::rejestr_czytaj(klucz, nazwa).map_err(E::from)
    }

    fn zapisz(&self, klucz: &str, nazwa: &str, wartosc: &str, typ: i64) -> Result<(), E> {
        zmiany_hosta::rejestr_zapisz(klucz, nazwa, wartosc, typ).map_err(E::from)
    }

    fn usun(&self, klucz: &str, nazwa: &str) -> Result<(), E> {
        zmiany_hosta::rejestr_usun(klucz, nazwa).map_err(E::from)
    }

    fn oglos(&self) -> Result<(), E> {
        zmiany_hosta::oglos_srodowisko().map_err(E::from)
    }
}

fn env_do_os(env: &Map<String, Value>) -> HashMap<String, OsString> {
    let mut mapa = HashMap::new();
    for (klucz, wartosc) in env {
        let tekst = match wartosc {
            Value::String(s) => s.clone(),
            Value::Null => continue,
            inne => tekst_pythona(inne),
        };
        mapa.insert(klucz.clone(), OsString::from(tekst));
    }
    mapa
}

fn env_tekst(env: &Map<String, Value>) -> HashMap<String, String> {
    let mut mapa = HashMap::new();
    for (klucz, wartosc) in env {
        let tekst = match wartosc {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            inne => tekst_pythona(inne),
        };
        mapa.insert(klucz.clone(), tekst);
    }
    mapa
}

fn blad_opis(e: &Blad) -> String {
    match e {
        Blad::System { zrodlo, .. } => zrodlo
            .raw_os_error()
            .map(system::opis_bledu)
            .unwrap_or_else(|| zrodlo.to_string()),
        _ => e.to_string(),
    }
}

fn czy_oserror_akt(e: &BladAkt) -> bool {
    matches!(
        e,
        BladAkt::Blad(Blad::System { .. })
            | BladAkt::Blad(Blad::Komunikat {
                rodzaj: Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety,
                ..
            })
            | BladAkt::Wywolanie(Wywolanie { oserror: true, .. })
    )
}

fn wykonaj_autostart_akt(argv: &[String]) -> Result<(i32, String), BladAkt> {
    let mut przerwanie = || sygnaly::sprawdz();
    zmiany_hosta::uruchom_domyslnie(argv, 60.0, &mut przerwanie).map_err(BladAkt::Blad)
}

fn autostart_stan_natywny<E: From<Blad>>(
    u: &Uklad,
    env: &Map<String, Value>,
    wykonaj: &mut autostart::Wykonaj<'_, E>,
) -> Result<Value, E> {
    let system_auto = autostart::system_wybierz(None).map_err(E::from)?;
    let kto_windows = if system_auto == "windows" {
        autostart::uzytkownik_windows().map_err(E::from)?
    } else {
        String::new()
    };
    let kto_posix = if system_auto == "linux" {
        autostart::uzytkownik_posix().map_err(E::from)?
    } else {
        String::new()
    };
    let uid = if system_auto == "macos" { autostart::uid() } else { 0 };
    let env_os = env_do_os(env);
    let rejestr = RejestrNatywny;
    let rejestr_ref: &dyn zmiany_hosta::Rejestr<E> = &rejestr;
    let rejestr_op = if system_auto == "windows" {
        Some(rejestr_ref)
    } else {
        None
    };
    autostart::stan::<E>(
        u,
        wykonaj,
        Some(system_auto.as_str()),
        None,
        rejestr_op,
        &env_os,
        &kto_windows,
        &kto_posix,
        uid,
    )
}

fn autostart_wlacz_natywny<E: From<Blad>>(
    u: &Uklad,
    argv: &[String],
    env: &Map<String, Value>,
    wykonaj: &mut autostart::Wykonaj<'_, E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, E> {
    let system_auto = autostart::system_wybierz(None).map_err(E::from)?;
    let kto_windows = if system_auto == "windows" {
        autostart::uzytkownik_windows().map_err(E::from)?
    } else {
        String::new()
    };
    let uid = if system_auto == "macos" { autostart::uid() } else { 0 };
    let env_os = env_do_os(env);
    let rejestr = RejestrNatywny;
    let rejestr_ref: &dyn zmiany_hosta::Rejestr<E> = &rejestr;
    let rejestr_op = if system_auto == "windows" {
        Some(rejestr_ref)
    } else {
        None
    };
    autostart::wlacz::<E>(
        u,
        argv,
        wykonaj,
        true,
        Some(system_auto.as_str()),
        None,
        rejestr_op,
        &env_os,
        None,
        &kto_windows,
        uid,
        autostart::PRZERWA_LAUNCHCTL,
        przerwanie,
    )
}

fn bez_prefixu_nt(p: PathBuf) -> PathBuf {
    let tekst = p.to_string_lossy().into_owned();
    if let Some(reszta) = tekst.strip_prefix("\\\\?\\")
        && reszta.as_bytes().get(1) == Some(&b':')
    {
        return PathBuf::from(reszta);
    }
    p
}

fn binarka_biezaca() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("jarvo"));
    bez_prefixu_nt(system::pathlib(exe.as_os_str()))
}

/// Nazwa binarki natywnej wersji (`jarvo` na POSIX, `jarvo.exe` na Windows).
fn nazwa_binarki() -> &'static str {
    if cfg!(windows) { "jarvo.exe" } else { "jarvo" }
}

/// Czy katalog ma kod Jarva (`jarvo/start.py` albo `vendor/natywne.lock.json`).
fn ma_kod(katalog: &Path) -> bool {
    katalog.join("jarvo").join("start.py").is_file() || katalog.join("vendor").join("natywne.lock.json").is_file()
}

/// Czy `app` to archiwum kodu Rust bez binarki (`rust/jarvo/Cargo.toml`).
fn archiwum_rust(app: &Path) -> bool {
    app.join("rust").join("jarvo").join("Cargo.toml").is_file()
}

/// Czy `app` to wersja Pythona (`jarvo/start.py` bez `rust/jarvo/Cargo.toml`).
fn wersja_python(app: &Path) -> bool {
    !archiwum_rust(app) && app.join("jarvo").join("start.py").is_file()
}

/// Czy katalog wygląda na wersję Jarva: kod, archiwum Rust albo binarka natywna w `bin/`.
fn wyglada_na_wersje(app: &Path) -> bool {
    ma_kod(app) || archiwum_rust(app) || app.join("bin").join(nazwa_binarki()).is_file()
}

/// Binarka natywnej wersji `app`: wymaga `vendor/natywne.lock.json` i `bin/jarvo(.exe)` (lokalizacja obowiązująca).
fn binarka_natywna(app: &Path) -> Option<PathBuf> {
    if !app.join("vendor").join("natywne.lock.json").is_file() {
        return None;
    }
    let bin = app.join("bin").join(nazwa_binarki());
    if bin.is_file() {
        Some(system::pathlib(bin.as_os_str()))
    } else {
        None
    }
}

/// Błąd braku plików wersji jako `FileNotFoundError`: rdzeń obsługuje go jak błąd uruchomienia instalatora (kod 126).
fn brak_pliku_wersji(tekst: String) -> BladAkt {
    BladAkt::Blad(Blad::komunikat(Rodzaj::BrakPliku, tekst))
}

/// Ścieżka instalacyjnego Pythona 3.13 (`<stan>/narzedzia.json`, wpis `python313`), bez szukania w PATH.
fn python313_instalacji(u: &Uklad) -> Result<PathBuf, BladAkt> {
    let narz = srodowisko::narzedzia(u);
    let katalog = narz
        .get("python313")
        .and_then(|v| v.get("katalog"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let Some(katalog) = katalog else {
        return Err(brak_pliku_wersji(format!(
            "brak instalacyjnego Pythona 3.13 (wpis python313 w {})",
            tekst_sciezki(&u.stan.join("narzedzia.json"))
        )));
    };
    let k = system::pathlib(OsStr::new(katalog));
    let p = if cfg!(windows) {
        k.join("python.exe")
    } else {
        k.join("bin").join("python3")
    };
    let p = system::pathlib(p.as_os_str());
    if !p.is_file() {
        return Err(brak_pliku_wersji(format!(
            "brak instalacyjnego Pythona 3.13: {} (wpis python313 w {})",
            tekst_sciezki(&p),
            tekst_sciezki(&u.stan.join("narzedzia.json"))
        )));
    }
    Ok(p)
}

/// Odmowa, gdy w katalogu wersji nie ma instalatora, którego można uruchomić bez bieżącej binarki.
fn brak_instalatora(app: &Path) -> BladAkt {
    let powod = if archiwum_rust(app) {
        format!(
            "w katalogu wersji {} jest kod Rust bez binarki: brak {} (binarkę z wydania pobiera crate::wydanie::zapewnij)",
            tekst_sciezki(app),
            tekst_sciezki(&app.join("bin").join(nazwa_binarki()))
        )
    } else if app.join("vendor").join("natywne.lock.json").is_file() {
        format!(
            "w katalogu wersji {} brak binarki {} (wersja natywna ma vendor/natywne.lock.json i bin/jarvo)",
            tekst_sciezki(app),
            tekst_sciezki(&app.join("bin").join(nazwa_binarki()))
        )
    } else {
        format!(
            "w katalogu wersji {} brak instalatora (potrzebne bin/jarvo z manifestem albo jarvo/start.py wersji Pythona)",
            tekst_sciezki(app)
        )
    };
    brak_pliku_wersji(powod)
}

/// Katalog kodu bieżącej binarki: najbliższy katalog nad argv[0] (bez rozwijania dowiązań) albo nad
/// `current_exe()`, z `jarvo/start.py`, `vendor/natywne.lock.json` lub `rust/jarvo/Cargo.toml`.
fn katalog_kodu_biezacego() -> PathBuf {
    let argv0 = std::env::args_os().next().unwrap_or_default();
    let z_argv = if Path::new(&argv0).components().count() > 1 {
        Some(argv0)
    } else {
        system::ktory(&argv0, None)
    };
    let program = z_argv
        .and_then(|p| system::abspath(&p).ok())
        .map(|p| bez_prefixu_nt(system::pathlib(p.as_os_str())))
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .map(|p| bez_prefixu_nt(system::pathlib(p.as_os_str())))
        })
        .unwrap_or_default();
    if let Some(k) = program.ancestors().skip(1).find(|k| wyglada_na_wersje(k)) {
        return k.to_path_buf();
    }
    if let Ok(exe) = std::env::current_exe() {
        let exe = bez_prefixu_nt(system::pathlib(exe.as_os_str()));
        if let Some(k) = exe.ancestors().skip(1).find(|k| wyglada_na_wersje(k)) {
            return k.to_path_buf();
        }
    }
    program.parent().map(Path::to_path_buf).unwrap_or_default()
}

/// Czy `app` to katalog kodu, z którego działa ta binarka (ta sama wersja, nie „inna wersja”).
fn czy_kod_biezacy(app: &Path) -> bool {
    let biez = katalog_kodu_biezacego();
    biez == app || instalator::ten_sam_katalog(&biez, app).unwrap_or(false)
}

fn katalog_aplikacji_natywny(u: &Uklad) -> PathBuf {
    let biez = srodowisko::biezace(u);
    if let Some(Value::String(app)) = biez.get("app")
        && !app.is_empty()
    {
        let p = system::pathlib(OsStr::new(app));
        if ma_kod(&p) || archiwum_rust(&p) {
            return p;
        }
    }
    katalog_kodu_biezacego()
}

fn uklad_instalacji_natywny(u: &Uklad, env: &Map<String, Value>) -> Result<Uklad, BladAkt> {
    if env.get("JARVO_ROOT").is_some_and(prawdziwa) {
        let h = env_tekst(env);
        if instalator::korzen_domyslny(u, Some(&h)).map_err(blad_i_do_akt)? {
            let mut bez = env.clone();
            bez.remove("JARVO_ROOT");
            match sciezki::uklad(&rdzen_od::EnvWartosci(&bez)) {
                Ok(u2) => return Ok(u2),
                Err(Blad::Komunikat {
                    rodzaj: Rodzaj::Uklad, ..
                }) => {}
                Err(e) => return Err(BladAkt::Blad(e)),
            }
        }
    }
    Ok(u.clone())
}

fn env_podprocesu_natywny(u: &Uklad, env: &Map<String, Value>) -> Result<Map<String, Value>, BladAkt> {
    let mut wynik = Map::new();
    for (klucz, wartosc) in env {
        let gora = klucz.to_uppercase();
        if gora != "JARVO_TOKEN" && gora != "JARVO_REF" {
            wynik.insert(klucz.clone(), wartosc.clone());
        }
    }
    let h = env_tekst(env);
    if instalator::korzen_domyslny(u, Some(&h)).map_err(blad_i_do_akt)? {
        wynik.remove("JARVO_ROOT");
    }
    Ok(wynik)
}

fn env_floty_natywny(env: &Map<String, Value>) -> Map<String, Value> {
    let mut wynik = Map::new();
    for (klucz, wartosc) in env {
        if srodowisko::przechodzi(klucz) {
            wynik.insert(klucz.clone(), wartosc.clone());
        }
    }
    wynik
}

fn uruchom_tekst(argv: &[String], czas: f64) -> Option<String> {
    let pierwszy = argv.first()?;
    if !Path::new(pierwszy).is_file() {
        return None;
    }
    let mut cmd = Command::new(pierwszy);
    cmd.args(argv[1..].iter().map(String::as_str));
    cmd.stdin(Stdio::null());
    let mut przerwanie = || Ok::<(), BladAkt>(());
    let wynik = proces::wynik::<BladAkt>(
        &mut cmd,
        fundament::limit_czasu(czas),
        false,
        None,
        &mut przerwanie,
        &mut proces::spij,
    );
    let Ok(wynik) = wynik else {
        return None;
    };
    let Ok(Some(w)) = wynik else {
        return None;
    };
    if proces::kod(w.status) == 0 {
        Some(String::from_utf8_lossy(&w.stdout).into_owned())
    } else {
        None
    }
}

/// `czytaj_magazyn`: klucz GitHuba z magazynu systemu albo pliku 0600 `<dane>/jarvo/konfig/github-token`.
pub(crate) fn czytaj_magazyn_natywny(u: &Uklad) -> Result<Option<String>, BladAkt> {
    if cfg!(windows) {
        return Ok(rdzen::klucz_dobry(rdzen::magazyn_windows().as_deref()));
    }
    if cfg!(target_os = "macos") {
        let argv = vec![
            "/usr/bin/security".to_owned(),
            "find-generic-password".to_owned(),
            "-s".to_owned(),
            rdzen::MAGAZYN.to_owned(),
            "-w".to_owned(),
        ];
        let wynik = uruchom_tekst_strip(&argv, 20.0);
        return Ok(rdzen::klucz_dobry(wynik.as_deref()));
    }
    if let Some(narzedzie) = system::ktory(
        OsStr::new("secret-tool"),
        Some(OsStr::new("/usr/bin:/bin:/usr/local/bin")),
    ) {
        let argv = vec![
            narzedzie.to_string_lossy().into_owned(),
            "lookup".to_owned(),
            "service".to_owned(),
            rdzen::MAGAZYN.to_owned(),
        ];
        if let Some(tekst) = uruchom_tekst(&argv, 20.0) {
            let tekst = system::py_strip(&tekst);
            if let Some(klucz) = rdzen::klucz_dobry(Some(tekst)) {
                return Ok(Some(klucz));
            }
        }
    }
    let plik = u.jarvo_dane().join("konfig").join("github-token");
    if plik.is_file() {
        let ok_prawa = if cfg!(windows) {
            true
        } else {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::metadata(&plik)
                    .map(|m| m.permissions().mode() & 0o077 == 0)
                    .unwrap_or(false)
            }
            #[cfg(not(unix))]
            {
                true
            }
        };
        if ok_prawa && let Ok(tekst) = przenosne::czytaj_tekst(&plik, przenosne::Kodowanie::Utf8, 10) {
            let pierwsza = fundament::tekst::linie(&tekst).first().copied().unwrap_or("");
            return Ok(rdzen::klucz_dobry(Some(pierwsza)));
        }
    }
    Ok(None)
}

fn uruchom_tekst_strip(argv: &[String], czas: f64) -> Option<String> {
    uruchom_tekst(argv, czas).map(|t| system::py_strip(&t).to_owned())
}

fn http_natywne(
    zadanie: &ZadanieHttp,
    limit: Option<usize>,
    odbiornik: &mut dyn FnMut(&[u8]) -> Result<(), BladAkt>,
) -> Result<(), BladHttp> {
    let czas = Duration::try_from_secs_f64(zadanie.czas)
        .ok()
        .filter(|d| !d.is_zero())
        .unwrap_or(Duration::from_secs(60));
    let klient = fundament::siec::Klient::z_limitem(czas).map_err(|e| BladHttp::Siec {
        nazwa: "OSError".to_owned(),
        powod: e.to_string(),
    })?;
    let mut naglowki = zadanie.naglowki.clone();
    if let Some(klucz) = &zadanie.klucz_api {
        naglowki.push(("Authorization".to_owned(), format!("Bearer {klucz}")));
    }
    let odp = klient
        .odpowiedz(&zadanie.url, "jarvo-aktualizacja", &naglowki, 0)
        .map_err(|powod| BladHttp::Siec {
            nazwa: "URLError".to_owned(),
            powod,
        })?;
    let kod = i32::from(odp.status());
    let naglowki = odp
        .header("X-RateLimit-Remaining")
        .map(|v| vec![("X-RateLimit-Remaining".to_owned(), v.to_owned())])
        .unwrap_or_default();
    if kod >= 400 || (300..400).contains(&kod) {
        return Err(BladHttp::Http { kod, naglowki });
    }
    let mut czytnik = odp.into_reader();
    let mut bufor = [0u8; 65536];
    let mut razem = 0usize;
    loop {
        if let Some(l) = limit
            && razem >= l
        {
            break;
        }
        let n = match czytnik.read(&mut bufor) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                return Err(BladHttp::Urwane {
                    nazwa: "IncompleteRead".to_owned(),
                });
            }
            Err(e) => {
                return Err(BladHttp::Siec {
                    nazwa: "OSError".to_owned(),
                    powod: e.to_string(),
                });
            }
        };
        let dane = if let Some(l) = limit {
            &bufor[..n.min(l - razem)]
        } else {
            &bufor[..n]
        };
        razem += dane.len();
        if let Err(e) = odbiornik(dane) {
            return Err(BladHttp::Odbior(e));
        }
    }
    Ok(())
}

/// Zależności aktualizacji: czas, sieć, pliki, sąsiedzi i globalne funkcje modułu.
#[derive(Debug)]
pub(crate) struct ZaleznosciNatywne {
    start: Instant,
    bin_wydania: Option<(PathBuf, PathBuf)>,
}

impl ZaleznosciNatywne {
    pub(crate) fn nowy() -> Self {
        ZaleznosciNatywne {
            start: Instant::now(),
            bin_wydania: None,
        }
    }

    fn binarka_z_wydania(&self, app: &Path) -> Option<PathBuf> {
        let (katalog, bin) = self.bin_wydania.as_ref()?;
        if katalog == app || instalator::ten_sam_katalog(katalog, app).unwrap_or(false) {
            Some(bin.clone())
        } else {
            None
        }
    }

    fn argv_wersji(
        &mut self,
        u: &Uklad,
        app: &Path,
        argumenty: &[String],
        env: &Map<String, Value>,
    ) -> Result<Vec<String>, BladAkt> {
        if let Some(bin) = binarka_natywna(app).or_else(|| self.binarka_z_wydania(app)) {
            let mut argv = vec![tekst_sciezki(&bin)];
            argv.extend(self.argumenty_korzenia(u, env)?);
            argv.extend(argumenty.iter().cloned());
            return Ok(argv);
        }
        if wersja_python(app) {
            let python = python313_instalacji(u)?;
            let start = app.join("jarvo").join("start.py");
            let mut argv = vec![
                tekst_sciezki(&python),
                "-I".to_owned(),
                "-u".to_owned(),
                "-X".to_owned(),
                "utf8".to_owned(),
                tekst_sciezki(&start),
            ];
            argv.extend(self.argumenty_korzenia(u, env)?);
            argv.extend(argumenty.iter().cloned());
            return Ok(argv);
        }
        if czy_kod_biezacy(app) {
            let mut argv = vec![tekst_sciezki(&binarka_biezaca())];
            argv.extend(self.argumenty_korzenia(u, env)?);
            argv.extend(argumenty.iter().cloned());
            return Ok(argv);
        }
        Err(brak_instalatora(app))
    }
}

impl Zaleznosci for ZaleznosciNatywne {
    fn teraz(&mut self) -> Result<f64, BladAkt> {
        Ok(SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64()))
    }

    fn mono(&mut self) -> Result<f64, BladAkt> {
        Ok(self.start.elapsed().as_secs_f64())
    }

    fn strftime(&mut self, format: &str) -> Result<String, BladAkt> {
        Ok(rdzen::strftime_lokalny(format))
    }

    fn sen(&mut self, sekundy: f64, przerwanie: &mut Przerwanie<'_>) -> Result<(), BladAkt> {
        match fundament::sen_z_przerwaniem(sekundy, przerwanie) {
            Ok(()) => Ok(()),
            Err(Blad::System { zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::Interrupted => Err(BladAkt::Przerwanie),
            Err(e) => Err(BladAkt::Blad(e)),
        }
    }

    fn ktory(&mut self, nazwa: &str, path: Option<&str>) -> Result<Option<String>, BladAkt> {
        Ok(system::ktory(OsStr::new(nazwa), path.map(OsStr::new)).map(|p| p.to_string_lossy().into_owned()))
    }

    fn getpid(&mut self) -> Result<i32, BladAkt> {
        Ok(i32::try_from(std::process::id()).unwrap_or(i32::MAX))
    }

    fn czytaj_plik(&mut self, p: &Path, limit: usize) -> Result<Vec<u8>, BladAkt> {
        let plik = fs::File::open(p).map_err(|e| BladAkt::Blad(Blad::systemu(e, p)))?;
        let mut dane = Vec::new();
        plik.take(limit as u64)
            .read_to_end(&mut dane)
            .map_err(|e| BladAkt::Blad(Blad::systemu(e, p)))?;
        Ok(dane)
    }

    fn http(
        &mut self,
        zadanie: &ZadanieHttp,
        limit: Option<usize>,
        odbiornik: &mut dyn FnMut(&[u8]) -> Result<(), BladAkt>,
    ) -> Result<(), BladHttp> {
        http_natywne(zadanie, limit, odbiornik)
    }

    fn proces_przechwyc(
        &mut self,
        argv: &[String],
        czas: f64,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<(i32, Vec<u8>), BladAkt> {
        let Some(pierwszy) = argv.first() else {
            return Err(BladAkt::Wywolanie(Wywolanie {
                typ: "IndexError".to_owned(),
                tekst: "list index out of range".to_owned(),
                pobierania: false,
                oserror: false,
                archivum: false,
                slad: None,
            }));
        };
        let mut cmd = Command::new(pierwszy);
        cmd.args(argv[1..].iter().map(String::as_str));
        cmd.stdin(Stdio::null());
        let mut pr = || przerwanie().map_err(|_| BladAkt::Przerwanie);
        let wynik = proces::wynik::<BladAkt>(
            &mut cmd,
            fundament::limit_czasu(czas),
            false,
            None,
            &mut pr,
            &mut proces::spij,
        );
        match wynik {
            Err(e) => Err(e),
            Ok(Err(e)) => Err(BladAkt::Blad(Blad::systemu(e, Path::new(pierwszy)))),
            Ok(Ok(None)) => Err(BladAkt::Wywolanie(Wywolanie {
                typ: "TimeoutExpired".to_owned(),
                tekst: format!("Command '{pierwszy}' timed out after {czas} seconds"),
                pobierania: false,
                oserror: false,
                archivum: false,
                slad: None,
            })),
            Ok(Ok(Some(w))) => Ok((proces::kod(w.status), w.stdout)),
        }
    }

    fn head_gita(&mut self, app: &Path) -> Result<Option<String>, BladAkt> {
        instalator::head_gita(app).map_err(blad_i_do_akt)
    }

    fn katalog_aplikacji(&mut self, u: &Uklad) -> Result<PathBuf, BladAkt> {
        Ok(katalog_aplikacji_natywny(u))
    }

    fn python_jarva(&mut self, u: &Uklad) -> Result<PathBuf, BladAkt> {
        python313_instalacji(u)
    }

    fn argumenty_korzenia(&mut self, u: &Uklad, env: &Map<String, Value>) -> Result<Vec<String>, BladAkt> {
        let h = env_tekst(env);
        instalator::argumenty_korzenia(u, Some(&h)).map_err(blad_i_do_akt)
    }

    fn polecenie_jarva(
        &mut self,
        u: &Uklad,
        argumenty: &[String],
        env: &Map<String, Value>,
    ) -> Result<Vec<String>, BladAkt> {
        let biez = srodowisko::biezace(u);
        if let Some(Value::String(app)) = biez.get("app")
            && !app.is_empty()
        {
            let p = system::pathlib(OsStr::new(app));
            if wyglada_na_wersje(&p) {
                return self.argv_wersji(u, &p, argumenty, env);
            }
        }
        let mut argv = vec![tekst_sciezki(&binarka_biezaca())];
        argv.extend(self.argumenty_korzenia(u, env)?);
        argv.extend(argumenty.iter().cloned());
        Ok(argv)
    }

    fn ten_sam_katalog(&mut self, a: &str, b: &Path) -> Result<bool, BladAkt> {
        instalator::ten_sam_katalog(Path::new(a), b).map_err(blad_i_do_akt)
    }

    fn bezwzgledny(&mut self, u: &Uklad) -> Result<Uklad, BladAkt> {
        instalator::bezwzgledny(u).map_err(blad_i_do_akt)
    }

    fn uklad_instalacji(&mut self, u: &Uklad, env: &Map<String, Value>) -> Result<Uklad, BladAkt> {
        uklad_instalacji_natywny(u, env)
    }

    fn env_podprocesu(&mut self, u: &Uklad, env: &Map<String, Value>) -> Result<Map<String, Value>, BladAkt> {
        env_podprocesu_natywny(u, env)
    }

    fn env_floty(&mut self, env: &Map<String, Value>) -> Result<Map<String, Value>, BladAkt> {
        Ok(env_floty_natywny(env))
    }

    fn stan_autostartu(&mut self, u: &Uklad, ot: &dyn Otoczenie) -> Result<Map<String, Value>, BladAkt> {
        if !u.stan.is_dir() {
            let mut mapa = Map::new();
            mapa.insert("sprawdzony".to_owned(), Value::Bool(false));
            mapa.insert("powod".to_owned(), Value::String("brak instalacji".to_owned()));
            return Ok(mapa);
        }
        let env = ot.env()?;
        let mut wykonaj = |argv: &[String]| wykonaj_autostart_akt(argv);
        match autostart_stan_natywny::<BladAkt>(u, &env, &mut wykonaj) {
            Ok(v) => Ok(v.as_object().cloned().unwrap_or_default()),
            Err(BladAkt::Przerwanie) => Err(BladAkt::Przerwanie),
            Err(e) => {
                let skrot: String = e.tekst().chars().take(120).collect();
                let mut mapa = Map::new();
                mapa.insert("sprawdzony".to_owned(), Value::Bool(false));
                mapa.insert("powod".to_owned(), Value::String(format!("{}: {skrot}", e.typ())));
                Ok(mapa)
            }
        }
    }

    fn stan_serwisu(&mut self, u: &Uklad, _ot: &dyn Otoczenie) -> Result<Option<Value>, BladAkt> {
        if !u.stan.is_dir() {
            return Ok(None);
        }
        match jarvo_kanal::status(u) {
            Ok(v) => {
                if v.is_object() {
                    Ok(Some(v))
                } else {
                    let mut mapa = Map::new();
                    mapa.insert("stan".to_owned(), v);
                    Ok(Some(Value::Object(mapa)))
                }
            }
            Err(_) => Ok(None),
        }
    }

    fn uruchom_serwis(&mut self, u: &Uklad, ot: &dyn Otoczenie, log: Option<&WspolneRef>) -> Result<(), BladAkt> {
        if let Err(e) = nadzorca::zdejmij_zatrzymanie(u, &nadzorca::BezPrzerwania) {
            let opis = blad_opis(&e);
            return Err(BladAkt::akt(format!(
                "nie zdjąłem znacznika zatrzymania {} ({opis}), a przy nim serwis od razu się kończy. Usuń ten plik i \
                 uruchom `jarvo up`.",
                tekst_sciezki(&nadzorca::plik_zatrzymania(u))
            )));
        }
        let env = ot.env()?;
        let argv = self.polecenie_jarva(u, &["serwis".to_owned()], &env)?;
        let auto = self.stan_autostartu(u, ot)?;
        let autostart_on = auto.get("wlaczony").is_some_and(prawdziwa)
            && auto.get("nasz").is_some_and(prawdziwa)
            && auto
                .get("mechanizm")
                .and_then(Value::as_str)
                .is_some_and(|m| instalator::MECHANIZMY_STARTU.contains(&m));
        let pisz = |tekst: &str| -> Result<(), BladAkt> {
            match log {
                Some(w) => rdzen::podlog_przebiegu(w, tekst),
                None => {
                    let mut wyjscie = io::stdout().lock();
                    let _ = wyjscie
                        .write_all(tekst.as_bytes())
                        .and_then(|()| wyjscie.write_all(b"\n"))
                        .and_then(|()| wyjscie.flush());
                    Ok(())
                }
            }
        };
        if autostart_on {
            let mut wykonaj = |argv: &[String]| wykonaj_autostart_akt(argv);
            let mut przerwanie = || sygnaly::sprawdz();
            let (ruszyl, powod) =
                match autostart_wlacz_natywny::<BladAkt>(u, &argv, &env, &mut wykonaj, &mut przerwanie) {
                    Ok(v) => {
                        let r = v.get("uruchomiony").is_some_and(prawdziwa);
                        let uwagi = v
                            .get("uwagi")
                            .and_then(Value::as_array)
                            .map(|a| a.iter().map(tekst_pythona).collect::<Vec<_>>().join("; "))
                            .unwrap_or_default();
                        (r, uwagi)
                    }
                    Err(BladAkt::Przerwanie) => return Err(BladAkt::Przerwanie),
                    Err(e) => {
                        let skrot: String = e.tekst().chars().take(160).collect();
                        (false, format!("{}: {skrot}", e.typ()))
                    }
                };
            if ruszyl {
                let koniec = Instant::now() + Duration::from_secs_f64(instalator::CZAS_NADZORCY);
                loop {
                    if self.stan_serwisu(u, ot)?.is_some() {
                        return Ok(());
                    }
                    if Instant::now() >= koniec {
                        break;
                    }
                    sygnaly::sprawdz().map_err(|_| BladAkt::Przerwanie)?;
                    std::thread::sleep(Duration::from_secs(1));
                }
                pisz(&format!(
                    "autostart nie uruchomił serwisu (nadzorca nie otworzył kanału w {} s): uruchamiam go w tle",
                    instalator::CZAS_NADZORCY as i64
                ))?;
            } else {
                pisz(&format!(
                    "autostart nie uruchomił serwisu ({}): uruchamiam go w tle",
                    if powod.is_empty() { "bez powodu" } else { &powod }
                ))?;
            }
        }
        let log_plik = u.logi.join(instalator::LOG_STARTU);
        instalator::przytnij_log(&log_plik, instalator::MAKS_LOGU_STARTU);
        let env_f: Vec<(String, String)> = env
            .iter()
            .filter(|(klucz, _)| srodowisko::przechodzi(klucz))
            .map(|(klucz, wartosc)| (klucz.clone(), tekst_pythona(wartosc)))
            .collect();
        instalator::uruchom_w_tle_core(&argv, &env_f, &log_plik, cfg!(windows)).map_err(blad_i_do_akt)?;
        Ok(())
    }

    fn wpisy_zmian_hosta(&mut self, u: &Uklad) -> Result<Vec<Value>, BladAkt> {
        zmiany_hosta::wpisy(u).map_err(BladAkt::Blad)
    }

    fn rada_instalacji(&mut self) -> Result<String, BladAkt> {
        Ok(cli::RADA_INSTALACJI.to_owned())
    }

    fn agenci_prosba(&mut self, u: &Uklad) -> Result<bool, BladAkt> {
        Ok(agenci::prosba(u))
    }

    fn agenci_wez_prosbe(&mut self, u: &Uklad) -> Result<bool, BladAkt> {
        Ok(agenci::wez_prosbe(u))
    }

    fn agenci_uruchom_w_tle(&mut self, u: &Uklad, ot: &dyn Otoczenie) -> Result<Option<i32>, BladAkt> {
        let env_ot = ot.env()?;
        let env_floty = env_floty_natywny(&env_ot);
        let env = env_podprocesu_natywny(u, &env_floty)?;
        let mut argv = self.polecenie_jarva(u, &["agent".to_owned(), "wdroz".to_owned()], &env_ot)?;
        if sciezki::LINUX
            && rdzen::w_jednostce_jarva(None)
            && let Some(systemd_run) = self.ktory("systemd-run", Some("/usr/bin:/bin"))?
        {
            let mut nowy = vec![
                systemd_run,
                "--user".to_owned(),
                "--scope".to_owned(),
                "--quiet".to_owned(),
                "--collect".to_owned(),
                "--".to_owned(),
            ];
            nowy.extend(argv);
            argv = nowy;
        }
        let mut uruchom = |_u: &Uklad, log: &Path| -> Result<Option<i32>, agenci::BladTla<BladAkt>> {
            match uruchom_w_tle_natywne(&argv, &env, log) {
                Ok(pid) => Ok(pid),
                Err(e) if czy_oserror_akt(&e) => Err(agenci::BladTla::OsError(e.tekst())),
                Err(e) => Err(agenci::BladTla::Inne(e)),
            }
        };
        agenci::uruchom_w_tle::<BladAkt>(u, &mut uruchom)
    }

    fn rozpakuj(&mut self, archiwum: &Path, cel: &Path) -> Result<(), BladAkt> {
        let mut przerwanie = || sygnaly::sprawdz();
        match pobieracz::rozpakuj(archiwum, cel, "tar.gz", 1, None, &mut przerwanie) {
            Ok(()) => Ok(()),
            Err(Blad::System { zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::Interrupted => Err(BladAkt::Przerwanie),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Tar,
                tekst,
            }) => Err(BladAkt::Wywolanie(Wywolanie {
                typ: "ReadError".to_owned(),
                tekst,
                pobierania: false,
                oserror: false,
                archivum: true,
                slad: None,
            })),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::BadZip,
                tekst,
            }) => Err(BladAkt::Wywolanie(Wywolanie {
                typ: "BadZipFile".to_owned(),
                tekst,
                pobierania: false,
                oserror: false,
                archivum: true,
                slad: None,
            })),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Pobieranie,
                tekst,
            }) => Err(BladAkt::Wywolanie(Wywolanie {
                typ: "BladPobierania".to_owned(),
                tekst,
                pobierania: true,
                oserror: false,
                archivum: false,
                slad: None,
            })),
            Err(e) => Err(BladAkt::Blad(e)),
        }
    }

    fn venvy_katalog(&mut self) -> Result<String, BladAkt> {
        Ok(venvy::KATALOG.to_owned())
    }

    fn venvy_zmienna(&mut self, nazwa: &str) -> Result<Option<String>, BladAkt> {
        Ok(venvy::ZMIENNE
            .iter()
            .find(|(klucz, _)| *klucz == nazwa)
            .map(|(_, wartosc)| (*wartosc).to_owned()))
    }

    fn usun_drzewo(&mut self, p: &Path, bledy: &mut Vec<String>) -> bool {
        let mut przerwanie = || sygnaly::sprawdz();
        match rdzen_od::usun_drzewo_z(p, bledy, &[], &mut przerwanie) {
            Ok(ok) => ok,
            Err(e) => {
                bledy.push(e.to_string());
                false
            }
        }
    }

    fn rozmiar(&mut self, p: &Path) -> i64 {
        rdzen_od::rozmiar_z(p, 500_000)
    }

    fn uzywaja(&mut self, katalog: &Path, lista: &[Proces], pomin: &HashSet<i32>) -> Vec<Proces> {
        let lista_od: Vec<rdzen_od::Proces> = lista
            .iter()
            .map(|p| rdzen_od::Proces {
                pid: p.pid,
                rodzic: p.rodzic,
                program: p.program.clone(),
                polecenie: p.polecenie.clone(),
                start: p.start,
            })
            .collect();
        rdzen_od::uzywaja(katalog, &lista_od, pomin)
            .into_iter()
            .map(|p| Proces {
                pid: p.pid,
                rodzic: p.rodzic,
                program: p.program,
                polecenie: p.polecenie,
                start: p.start,
            })
            .collect()
    }

    fn zawiera_sciezke(&mut self, tekst: &str, katalog: &Path) -> bool {
        rdzen_od::zawiera_sciezke(tekst, katalog)
    }

    fn api(&mut self) -> Result<String, BladAkt> {
        Ok(rdzen::API.to_owned())
    }

    fn kod_url(&mut self) -> Result<String, BladAkt> {
        Ok(rdzen::KOD.to_owned())
    }

    fn linux(&mut self) -> Result<bool, BladAkt> {
        Ok(sciezki::LINUX)
    }

    fn karty_w_toku_global(&mut self, u: &Uklad, przerwanie: &mut Przerwanie<'_>) -> Result<Vec<String>, BladAkt> {
        let mut k = Kontekst {
            d: &mut *self,
            przerwanie,
        };
        rdzen::karty_w_toku(&mut k, u)
    }

    fn zdalna_wersja_global(
        &mut self,
        r: &str,
        klucz: Option<&str>,
        env: &Map<String, Value>,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<String, BladAkt> {
        let mut k = Kontekst {
            d: &mut *self,
            przerwanie,
        };
        rdzen::zdalna_wersja(&mut k, r, klucz, env)
    }

    fn nowe_zmiany_global(
        &mut self,
        baza: Option<&str>,
        cel: &str,
        klucz: Option<&str>,
        env: &Map<String, Value>,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<(i64, Vec<Value>, bool), BladAkt> {
        let mut k = Kontekst {
            d: &mut *self,
            przerwanie,
        };
        rdzen::nowe_zmiany(&mut k, baza, cel, klucz, env)
    }

    fn sprzataj_global(
        &mut self,
        u: &Uklad,
        z: &mut dyn Zaplecze,
        log: Option<&WspolneRef>,
        app: Option<&Path>,
        dom: Option<&Path>,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<Value, BladAkt> {
        let wsp = log.cloned();
        let mut log_fn = |tekst: &str| match &wsp {
            Some(w) => rdzen::podlog_przebiegu(w, tekst),
            None => Ok(()),
        };
        let mut k = Kontekst {
            d: &mut *self,
            przerwanie,
        };
        rdzen::sprzataj(&mut k, u, z, &mut log_fn, app, dom)
    }

    fn w_jednostce_global(&mut self, cgroup: Option<&str>, _przerwanie: &mut Przerwanie<'_>) -> Result<bool, BladAkt> {
        Ok(rdzen::w_jednostce_jarva(cgroup))
    }

    fn sprawdz_dla_panelu_global(
        &mut self,
        u: &Uklad,
        ot: &mut dyn Otoczenie,
        magazyn: &mut MagazynFn<'_>,
        przerwanie: &mut Przerwanie<'_>,
    ) -> Result<Value, BladAkt> {
        let mut k = Kontekst {
            d: &mut *self,
            przerwanie,
        };
        rdzen::sprawdz_dla_panelu(&mut k, u, ot, magazyn)
    }

    fn polecenie_wersji(
        &mut self,
        u: &Uklad,
        app: &Path,
        argumenty: &[String],
        env: &Map<String, Value>,
    ) -> Result<Vec<String>, BladAkt> {
        self.argv_wersji(u, app, argumenty, env)
    }

    fn zainstaluj_wersje(&mut self, u: &Uklad, app: &Path, _opcje: &[String]) -> Result<Option<i32>, BladAkt> {
        if binarka_natywna(app).is_some() || self.binarka_z_wydania(app).is_some() {
            return Ok(None);
        }
        if archiwum_rust(app) {
            if czy_kod_biezacy(app) {
                return Ok(None);
            }
            let bin = crate::wydanie::zapewnij(app)?;
            let bin = system::pathlib(bin.as_os_str());
            if !bin.is_file() {
                return Err(brak_pliku_wersji(format!(
                    "wydanie wersji {} nie dało binarki {}",
                    tekst_sciezki(app),
                    tekst_sciezki(&bin)
                )));
            }
            self.bin_wydania = Some((app.to_path_buf(), bin));
            return Ok(None);
        }
        if wersja_python(app) {
            python313_instalacji(u)?;
            return Ok(None);
        }
        Err(brak_instalatora(app))
    }

    fn rdzen_python(&mut self) -> bool {
        false
    }

    fn kod_wersji_ok(&mut self, katalog: &Path) -> bool {
        ma_kod(katalog) || archiwum_rust(katalog)
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Instant;

    use serde_json::{Map, json};

    static LICZNIK: AtomicU32 = AtomicU32::new(0);

    struct Katalog(PathBuf);

    impl Katalog {
        fn nowy() -> Self {
            let numer = LICZNIK.fetch_add(1, Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!("jarvo-aktualizacja-test-{}-{numer}", std::process::id()));
            fs::create_dir_all(&p).unwrap();
            let p = system::realpath(p.as_os_str()).unwrap_or(p);
            Katalog(p)
        }

        fn sciezka(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Katalog {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn uklad(root: &Path) -> Uklad {
        let root = root.to_path_buf();
        let u = Uklad::z_pol([
            root.clone(),
            root.join("program"),
            root.join("dane"),
            root.join("stan"),
            root.join("logi"),
            root.join("cache"),
            root.join("build"),
        ]);
        for p in u.katalogi() {
            fs::create_dir_all(p).unwrap();
        }
        u
    }

    fn zapisz(p: &Path, tekst: &str) {
        if let Some(r) = p.parent() {
            fs::create_dir_all(r).unwrap();
        }
        fs::write(p, tekst).unwrap();
    }

    fn wersja_natywna(app: &Path) -> PathBuf {
        zapisz(&app.join("vendor").join("natywne.lock.json"), "{}\n");
        let bin = app.join("bin").join(nazwa_binarki());
        zapisz(&bin, "#!/bin/sh\n");
        bin
    }

    fn wersja_python(app: &Path) {
        zapisz(&app.join("jarvo").join("start.py"), "# start\n");
    }

    fn python313(u: &Uklad) -> PathBuf {
        let katalog = u.program.join("narzedzia").join("python313").join("3.13.17");
        let python = if cfg!(windows) {
            katalog.join("python.exe")
        } else {
            katalog.join("bin").join("python3")
        };
        zapisz(&python, "");
        zapisz(
            &u.stan.join("narzedzia.json"),
            &json!({"python313": {"wersja": "3.13.17+20261021", "katalog": tekst_sciezki(&katalog)}}).to_string(),
        );
        python
    }

    #[test]
    fn polecenie_wersji_natywna_bierze_bin_j_i_zachowuje_korzen_z_opcjami() {
        let t = Katalog::nowy();
        let u = uklad(&t.sciezka().join("root"));
        let app = u.program.join("app").join("wersja");
        let bin = wersja_natywna(&app);
        let mut d = ZaleznosciNatywne::nowy();
        let argumenty = vec!["instaluj".to_owned(), "--bez-startu".to_owned()];
        let argv = d.polecenie_wersji(&u, &app, &argumenty, &Map::new()).unwrap();
        assert_eq!(
            argv,
            vec![
                tekst_sciezki(&bin),
                "--korzen".to_owned(),
                tekst_sciezki(&u.root),
                "instaluj".to_owned(),
                "--bez-startu".to_owned(),
            ]
        );
    }

    #[test]
    fn polecenie_wersji_python_bierze_python313_z_instalacji_i_start_py() {
        let t = Katalog::nowy();
        let u = uklad(&t.sciezka().join("root"));
        let app = u.program.join("app").join("c69cbc2b");
        wersja_python(&app);
        let python = python313(&u);
        let mut d = ZaleznosciNatywne::nowy();
        let argv = d
            .polecenie_wersji(&u, &app, &["doctor".to_owned(), "--json".to_owned()], &Map::new())
            .unwrap();
        assert_eq!(
            argv,
            vec![
                tekst_sciezki(&python),
                "-I".to_owned(),
                "-u".to_owned(),
                "-X".to_owned(),
                "utf8".to_owned(),
                tekst_sciezki(&app.join("jarvo").join("start.py")),
                "--korzen".to_owned(),
                tekst_sciezki(&u.root),
                "doctor".to_owned(),
                "--json".to_owned(),
            ]
        );
        assert_ne!(argv[0], tekst_sciezki(&binarka_biezaca()));
    }

    #[test]
    fn wersja_python_bez_python313_odmawia_zamiast_biezacej_binarki() {
        let t = Katalog::nowy();
        let u = uklad(&t.sciezka().join("root"));
        let app = u.program.join("app").join("c69cbc2b");
        wersja_python(&app);
        let mut d = ZaleznosciNatywne::nowy();
        let blad = d
            .polecenie_wersji(&u, &app, &["instaluj".to_owned()], &Map::new())
            .unwrap_err();
        assert_eq!(blad.typ(), "FileNotFoundError");
        assert!(blad.tekst().contains("python313"), "{}", blad.tekst());
    }

    #[test]
    fn brak_plikow_wersji_to_bezpieczna_odmowa_nie_biezaca_binarka() {
        let t = Katalog::nowy();
        let u = uklad(&t.sciezka().join("root"));
        let app = u.program.join("app").join("pusty");
        fs::create_dir_all(&app).unwrap();
        let mut d = ZaleznosciNatywne::nowy();
        let blad = d
            .polecenie_wersji(&u, &app, &["instaluj".to_owned()], &Map::new())
            .unwrap_err();
        assert_eq!(blad.typ(), "FileNotFoundError");
        assert!(blad.tekst().contains("brak instalatora"), "{}", blad.tekst());
    }

    #[test]
    fn wersja_natywna_wymaga_manifestu_i_binarki_w_bin() {
        let t = Katalog::nowy();
        let u = uklad(&t.sciezka().join("root"));
        let mut d = ZaleznosciNatywne::nowy();

        let tylko_bin = u.program.join("app").join("tylko-bin");
        zapisz(&tylko_bin.join("bin").join(nazwa_binarki()), "");
        let blad = d
            .polecenie_wersji(&u, &tylko_bin, &["instaluj".to_owned()], &Map::new())
            .unwrap_err();
        assert_eq!(blad.typ(), "FileNotFoundError");

        let tylko_manifest = u.program.join("app").join("tylko-manifest");
        zapisz(&tylko_manifest.join("vendor").join("natywne.lock.json"), "{}\n");
        let blad = d
            .polecenie_wersji(&u, &tylko_manifest, &["instaluj".to_owned()], &Map::new())
            .unwrap_err();
        assert_eq!(blad.typ(), "FileNotFoundError");

        let stare_miejsce = u.program.join("app").join("stare-miejsce");
        zapisz(&stare_miejsce.join("vendor").join("natywne.lock.json"), "{}\n");
        zapisz(&stare_miejsce.join("jarvo").join(nazwa_binarki()), "");
        let blad = d
            .polecenie_wersji(&u, &stare_miejsce, &["instaluj".to_owned()], &Map::new())
            .unwrap_err();
        assert_eq!(blad.typ(), "FileNotFoundError");
    }

    #[test]
    fn archiwum_rust_bez_binarki_nie_uruchamia_start_py_ani_biezacej_binarki() {
        let t = Katalog::nowy();
        let u = uklad(&t.sciezka().join("root"));
        let app = u.program.join("app").join("nowa-rust");
        zapisz(&app.join("rust").join("jarvo").join("Cargo.toml"), "[package]\n");
        zapisz(&app.join("vendor").join("natywne.lock.json"), "{}\n");
        wersja_python(&app);
        let _ = python313(&u);
        let mut d = ZaleznosciNatywne::nowy();
        assert!(archiwum_rust(&app));
        assert!(!wersja_python(&app));
        let blad = d
            .polecenie_wersji(&u, &app, &["instaluj".to_owned()], &Map::new())
            .unwrap_err();
        assert_eq!(blad.typ(), "FileNotFoundError");
        assert!(blad.tekst().contains("Rust bez binarki"), "{}", blad.tekst());
    }

    #[test]
    fn archiwum_rust_z_wydania_bierze_pobrana_binarke() {
        let t = Katalog::nowy();
        let u = uklad(&t.sciezka().join("root"));
        let app = u.program.join("app").join("nowa-rust");
        zapisz(&app.join("rust").join("jarvo").join("Cargo.toml"), "[package]\n");
        let bin = t.sciezka().join("wydanie").join(nazwa_binarki());
        zapisz(&bin, "");
        let mut d = ZaleznosciNatywne {
            start: Instant::now(),
            bin_wydania: Some((app.clone(), system::pathlib(bin.as_os_str()))),
        };
        let argv = d
            .polecenie_wersji(&u, &app, &["instaluj".to_owned()], &Map::new())
            .unwrap();
        assert_eq!(
            argv,
            vec![
                tekst_sciezki(&bin),
                "--korzen".to_owned(),
                tekst_sciezki(&u.root),
                "instaluj".to_owned(),
            ]
        );
    }

    #[test]
    fn zainstaluj_wersje_oddaje_prawdziwy_proces_rdzeniowi_i_odmawia_braku_plikow() {
        let t = Katalog::nowy();
        let u = uklad(&t.sciezka().join("root"));
        let mut d = ZaleznosciNatywne::nowy();
        let natywna_app = u.program.join("app").join("natywna");
        wersja_natywna(&natywna_app);
        assert!(
            d.zainstaluj_wersje(&u, &natywna_app, &["--bez-startu".to_owned()])
                .unwrap()
                .is_none()
        );
        let python_app = u.program.join("app").join("python");
        wersja_python(&python_app);
        python313(&u);
        assert!(d.zainstaluj_wersje(&u, &python_app, &[]).unwrap().is_none());
        let pusty = u.program.join("app").join("pusty");
        fs::create_dir_all(&pusty).unwrap();
        let blad = d.zainstaluj_wersje(&u, &pusty, &[]).unwrap_err();
        assert_eq!(blad.typ(), "FileNotFoundError");
        assert!(blad.tekst().contains("brak instalatora"), "{}", blad.tekst());
    }

    #[test]
    fn polecenie_jarva_bierze_wersje_z_current_json_a_bez_niej_biezaca_binarke() {
        let t = Katalog::nowy();
        let u = uklad(&t.sciezka().join("root"));
        let app = u.program.join("app").join("python");
        wersja_python(&app);
        let python = python313(&u);
        zapisz(
            &u.program.join("current.json"),
            &json!({"app": tekst_sciezki(&app)}).to_string(),
        );
        let mut d = ZaleznosciNatywne::nowy();
        let argv = d.polecenie_jarva(&u, &["serwis".to_owned()], &Map::new()).unwrap();
        assert_eq!(
            argv,
            vec![
                tekst_sciezki(&python),
                "-I".to_owned(),
                "-u".to_owned(),
                "-X".to_owned(),
                "utf8".to_owned(),
                tekst_sciezki(&app.join("jarvo").join("start.py")),
                "--korzen".to_owned(),
                tekst_sciezki(&u.root),
                "serwis".to_owned(),
            ]
        );

        let natywna_app = u.program.join("app").join("natywna");
        let bin = wersja_natywna(&natywna_app);
        zapisz(
            &u.program.join("current.json"),
            &json!({"app": tekst_sciezki(&natywna_app)}).to_string(),
        );
        let argv = d.polecenie_jarva(&u, &["update".to_owned()], &Map::new()).unwrap();
        assert_eq!(
            argv,
            vec![
                tekst_sciezki(&bin),
                "--korzen".to_owned(),
                tekst_sciezki(&u.root),
                "update".to_owned(),
            ]
        );

        zapisz(&u.program.join("current.json"), "{\"app\": \"brak\"}");
        let argv = d.polecenie_jarva(&u, &["update".to_owned()], &Map::new()).unwrap();
        assert_eq!(argv[0], tekst_sciezki(&binarka_biezaca()));
    }

    #[test]
    fn python_jarva_to_python313_z_narzedzia_nie_binarka() {
        let t = Katalog::nowy();
        let u = uklad(&t.sciezka().join("root"));
        let mut d = ZaleznosciNatywne::nowy();
        let blad = d.python_jarva(&u).unwrap_err();
        assert_eq!(blad.typ(), "FileNotFoundError");
        let python = python313(&u);
        assert_eq!(tekst_sciezki(&d.python_jarva(&u).unwrap()), tekst_sciezki(&python));
    }

    #[test]
    fn kod_wersji_ok_rozpoznaje_pythona_manifest_i_rust() {
        let t = Katalog::nowy();
        let mut d = ZaleznosciNatywne::nowy();
        let pusty = t.sciezka().join("pusty");
        fs::create_dir_all(&pusty).unwrap();
        assert!(!d.kod_wersji_ok(&pusty));

        let python_app = t.sciezka().join("python");
        wersja_python(&python_app);
        assert!(d.kod_wersji_ok(&python_app));

        let manifest_app = t.sciezka().join("manifest");
        zapisz(&manifest_app.join("vendor").join("natywne.lock.json"), "{}\n");
        assert!(d.kod_wersji_ok(&manifest_app));

        let rust_app = t.sciezka().join("rust");
        zapisz(&rust_app.join("rust").join("jarvo").join("Cargo.toml"), "[package]\n");
        assert!(d.kod_wersji_ok(&rust_app));
    }
}
