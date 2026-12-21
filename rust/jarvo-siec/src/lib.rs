//! Adapter `panel_siec`: panel w sieci Tailscale bez Pythona.
//!
//! Logika ustawień, kluczy, Tailscale i poleceń jest w `jarvo_rdzen::panel_siec`; ta skrzynia dostarcza
//! wykonanie cech `Http`, `Procesy` i `Operacje` na systemie, plikach i środowisku procesu.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{Local, TimeZone};
use jarvo_rdzen::fundament::json::{dumps, prawdziwa, tekst_pythona};
use jarvo_rdzen::fundament::skrot::{hex, sha256_hex};
use jarvo_rdzen::instalator::{self, BladI};
use jarvo_rdzen::panel_siec as rdzen;
use jarvo_rdzen::przenosne;
use jarvo_rdzen::przy_uzyciu;
use jarvo_rdzen::sciezki::{MACOS, Uklad, WINDOWS};
use jarvo_rdzen::{Blad, Rodzaj, system};
use serde_json::{Map, Value};

const NAJWIECEJ_KLUCZY: usize = 5;

struct Adapter<'a> {
    u: &'a Uklad,
    env: &'a HashMap<String, String>,
}

fn teraz_epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// `_json(p)` z `hq/plugin/siec.py`: słownik z pliku albo `{}` (brak pliku, zły JSON, wartość nie-słownik).
fn czytaj_slownik(p: &Path) -> Map<String, Value> {
    let Ok(tekst) = przenosne::czytaj_tekst(p, przenosne::Kodowanie::Utf8, 1) else {
        return Map::new();
    };
    match serde_json::from_str::<Value>(&tekst) {
        Ok(Value::Object(mapa)) => mapa,
        _ => Map::new(),
    }
}

/// `str(wartosc or "")` dla wartości z JSON.
fn str_albo_pusty(v: Option<&Value>) -> String {
    match v {
        Some(x) if prawdziwa(x) => tekst_pythona(x),
        _ => String::new(),
    }
}

/// `nazwa_poprawna` z wtyczki HQ: etykiety hosta oddzielone kropką, łącznie 1..253 znaki.
fn czy_nazwa_poprawna(nazwa: &str) -> bool {
    if nazwa.is_empty() || nazwa.chars().count() > 253 {
        return false;
    }
    for etykieta in nazwa.split('.') {
        let bajty = etykieta.as_bytes();
        if bajty.is_empty() || bajty.len() > 63 {
            return false;
        }
        if !bajty[0].is_ascii_lowercase() && !bajty[0].is_ascii_digit() {
            return false;
        }
        if !bajty[1..]
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        {
            return false;
        }
    }
    true
}

/// `adres_poprawny` z wtyczki HQ: konkretny IP, nie wieloznaczny, nie pętla i nie multicast.
fn czy_adres_poprawny(adres: &str) -> bool {
    let tekst = system::py_strip(adres);
    if tekst.is_empty() {
        return false;
    }
    let (ip_tekst, zakres) = match tekst.split_once('%') {
        Some((a, z)) => (a, Some(z)),
        None => (tekst, None),
    };
    if let Some(z) = zakres
        && (z.is_empty() || z.contains('%'))
    {
        return false;
    }
    let Ok(ip) = ip_tekst.parse::<std::net::IpAddr>() else {
        return false;
    };
    if zakres.is_some() && !ip.is_ipv6() {
        return false;
    }
    !(ip.is_unspecified() || ip.is_loopback() || ip.is_multicast())
}

/// `bytes.fromhex(s)` z Pythona: pary cyfr szesnastkowych, białe znaki ASCII pomijane.
fn fromhex_py(s: &str) -> Option<Vec<u8>> {
    let mut cyfry = Vec::with_capacity(s.len());
    for z in s.chars() {
        if matches!(z, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c') {
            continue;
        }
        let cyfra = match z {
            '0'..='9' => (z as u8) - b'0',
            'a'..='f' => (z as u8) - b'a' + 10,
            'A'..='F' => (z as u8) - b'A' + 10,
            _ => return None,
        };
        cyfry.push(cyfra);
    }
    if cyfry.len() % 2 != 0 {
        return None;
    }
    let mut wynik = Vec::with_capacity(cyfry.len() / 2);
    for para in cyfry.chunks_exact(2) {
        wynik.push((para[0] << 4) | para[1]);
    }
    Some(wynik)
}

/// `Sesje(sc).sekret() is not None`: plik sekretu istnieje, jest poprawnym hexem i ma co najmniej 16 bajtów.
fn czy_sekret_poprawny(p: &Path) -> bool {
    let Ok(tekst) = przenosne::czytaj_tekst(p, przenosne::Kodowanie::Utf8, 1) else {
        return false;
    };
    let Some(bajty) = fromhex_py(system::py_strip(&tekst)) else {
        return false;
    };
    bajty.len() >= 16
}

fn chron(p: &Path) -> Result<(), Blad> {
    przenosne::chron(p, Some(p.is_dir()))
}

/// `min(86400, max(60, int(tekst)))` bez utraty dużych liczb.
fn ogranicz_waznosc(tekst: &str) -> Result<i64, Blad> {
    let s = system::py_strip(tekst);
    let (znak, cyfry) = match s.as_bytes().first() {
        Some(b'-') => (-1i64, &s[1..]),
        Some(b'+') => (1i64, &s[1..]),
        _ => (1i64, s),
    };
    if cyfry.is_empty() || !cyfry.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "invalid literal for int() with base 10: {}",
                system::repr_napisu(tekst)
            ),
        ));
    }
    let bez_zer = cyfry.trim_start_matches('0');
    if znak < 0 || bez_zer.is_empty() {
        return Ok(60);
    }
    if bez_zer.len() > 5 {
        return Ok(86400);
    }
    let wartosc: i64 = bez_zer.parse().unwrap_or(86400);
    Ok(wartosc.clamp(60, 86400))
}

/// 32 lub 64 bajty z systemowego źródła losowości.
fn losowe_bajty(ile: usize) -> Result<Vec<u8>, Blad> {
    let mut bajty = vec![0u8; ile];
    #[cfg(unix)]
    {
        use std::io::Read;
        let mut plik = fs::File::open("/dev/urandom").map_err(Blad::bez_sciezki)?;
        plik.read_exact(&mut bajty).map_err(Blad::bez_sciezki)?;
    }
    #[cfg(windows)]
    {
        if !wypelnij_losowe_windows(&mut bajty) {
            return Err(Blad::bez_sciezki(std::io::Error::other(
                "nie udało się pobrać losowych bajtów",
            )));
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        return Err(Blad::bez_sciezki(std::io::Error::other(
            "brak źródła losowych bajtów",
        )));
    }
    Ok(bajty)
}

#[cfg(windows)]
#[link(name = "advapi32")]
// SAFETY: deklaracja funkcji systemowej z poprawną sygnaturą typu C.
unsafe extern "system" {
    fn SystemFunction036(pb_buffer: *mut u8, cb_buffer: u32) -> u8;
}

#[cfg(windows)]
fn wypelnij_losowe_windows(bajty: &mut [u8]) -> bool {
    let Ok(ile) = u32::try_from(bajty.len()) else {
        return false;
    };
    // SAFETY: bufor ma `ile` bajtów; SystemFunction036 wypełnia go losowymi danymi.
    unsafe { SystemFunction036(bajty.as_mut_ptr(), ile) != 0 }
}

/// `nowy_kod()` z wtyczki HQ: `JRV-XXXX-XXXX-XXXX`, 60 bitów z Crockforda.
fn nowy_kod() -> Result<String, Blad> {
    const ZNAKI: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let bajty = losowe_bajty(8)?;
    let mut liczba = 0u64;
    for (i, b) in bajty.iter().enumerate() {
        liczba |= u64::from(*b) << (8 * i);
    }
    let mut kod = String::with_capacity(18);
    kod.push_str("JRV");
    for i in 0..12usize {
        if i % 4 == 0 {
            kod.push('-');
        }
        let indeks = ((liczba >> (5 * i)) & 0x1f) as usize;
        kod.push(char::from(ZNAKI[indeks]));
    }
    Ok(kod)
}

/// `hashlib.sha256(kod.strip().upper().encode()).hexdigest()`.
fn skrot_klucza(kod: &str) -> String {
    sha256_hex(system::py_strip(kod).to_uppercase().as_bytes())
}

fn usun_plik_jak_brak(p: &Path) -> Result<(), Blad> {
    match fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Blad::systemu(e, p)),
    }
}

/// `_sprzataj` z wtyczki HQ: usuwa wygasłe, zużyte i uszkodzone wpisy, zostawia najwyżej 4 ważne.
fn sprzataj_klucze(katalog: &Path, teraz: f64) -> Result<(), Blad> {
    let wpisy = fs::read_dir(katalog).map_err(|e| Blad::systemu(e, katalog))?;
    let mut wazne: Vec<(i128, PathBuf)> = Vec::new();
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| Blad::systemu(e, katalog))?;
        let p = wpis.path();
        let d = czytaj_slownik(&p);
        let wygasa = match d.get("wygasa") {
            None => Some(0i128),
            Some(Value::Bool(b)) => Some(if *b { 1 } else { 0 }),
            Some(Value::Number(n)) => n
                .as_i64()
                .map(i128::from)
                .or_else(|| n.as_u64().map(i128::from)),
            Some(_) => None,
        };
        let zuzyty = wpis.file_name().to_string_lossy().ends_with(".zuzyty");
        if zuzyty || !wygasa.is_some_and(|w| w as f64 > teraz) {
            usun_plik_jak_brak(&p)?;
        } else if let Some(w) = wygasa {
            wazne.push((w, p));
        }
    }
    wazne.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let nadmiar = wazne.len().saturating_sub(NAJWIECEJ_KLUCZY - 1);
    for (_, p) in wazne.into_iter().take(nadmiar) {
        usun_plik_jak_brak(&p)?;
    }
    Ok(())
}

fn blad_z_instalatora(blad: BladI) -> Blad {
    match blad {
        BladI::Rdzen(blad) => blad,
        inne => Blad::komunikat(Rodzaj::System, inne.tekst()),
    }
}

fn wypisz_do(tekst: &str, blad: bool) -> Result<(), Blad> {
    let wynik = if blad {
        let mut wyjscie = std::io::stderr().lock();
        wyjscie
            .write_all(tekst.as_bytes())
            .and_then(|()| wyjscie.write_all(b"\n"))
            .and_then(|()| wyjscie.flush())
    } else {
        let mut wyjscie = std::io::stdout().lock();
        wyjscie
            .write_all(tekst.as_bytes())
            .and_then(|()| wyjscie.write_all(b"\n"))
            .and_then(|()| wyjscie.flush())
    };
    wynik.map_err(Blad::bez_sciezki)
}

fn pole_napis(pola: &Value, klucz: &str) -> Option<String> {
    pola.get(klucz).and_then(Value::as_str).map(str::to_owned)
}

fn pole_prawda(pola: &Value, klucz: &str) -> bool {
    pola.get(klucz).is_some_and(prawdziwa)
}

impl rdzen::Http<Blad> for Adapter<'_> {
    fn zapytaj_http(&mut self, url: &str, czas: f64) -> Result<Option<(i64, Value)>, Blad> {
        let wynik = instalator::zapytaj_http_core(url, czas, &mut || Ok::<(), std::io::Error>(()))
            .map_err(blad_z_instalatora)?;
        Ok(wynik.map(|(kod, tresc)| (kod, tresc.unwrap_or(Value::Null))))
    }

    fn adresy(
        &mut self,
        ust: &Value,
        port: i64,
        sciezka: &str,
        bezposrednie: bool,
    ) -> Result<Vec<String>, Blad> {
        Ok(rdzen::adresy(ust, port, sciezka, bezposrednie))
    }
}

impl rdzen::Procesy<Blad> for Adapter<'_> {
    fn przerwanie(&mut self) -> Result<(), Blad> {
        Ok(())
    }

    fn spij(&mut self, sekundy: f64) -> Result<(), Blad> {
        if sekundy.is_finite() && sekundy > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(sekundy));
        }
        Ok(())
    }

    fn program_tailscale(&mut self) -> Result<Option<String>, Blad> {
        if let Some(path) = self.env.get("PATH") {
            if let Some(znaleziony) =
                system::ktory(OsStr::new("tailscale"), Some(OsStr::new(path.as_str())))
            {
                return Ok(Some(znaleziony.to_string_lossy().into_owned()));
            }
        } else if let Some(znaleziony) = rdzen::program_tailscale() {
            return Ok(Some(znaleziony));
        }
        let mut kandydaci: Vec<PathBuf> = Vec::new();
        if MACOS {
            kandydaci.push(PathBuf::from(
                "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
            ));
        }
        if WINDOWS {
            let program_files = self
                .env
                .get("ProgramFiles")
                .filter(|s| !s.is_empty())
                .map(String::as_str)
                .unwrap_or(r"C:\Program Files");
            let p = system::pathlib(OsStr::new(program_files))
                .join("Tailscale")
                .join("tailscale.exe");
            kandydaci.push(p);
        }
        Ok(kandydaci
            .into_iter()
            .find(|p| p.is_file())
            .map(|p| p.to_string_lossy().into_owned()))
    }
}

impl rdzen::Operacje<Blad> for Adapter<'_> {
    fn natywnie(&mut self) -> Result<bool, Blad> {
        Ok(przy_uzyciu::natywnie(self.u))
    }

    fn port_panelu(&mut self) -> Result<i64, Blad> {
        Ok(instalator::port_panelu_env(Some(self.env)))
    }

    fn env_procesu(&mut self) -> Result<Value, Blad> {
        let mut mapa = Map::new();
        for (k, v) in self.env {
            mapa.insert(k.clone(), Value::String(v.clone()));
        }
        Ok(Value::Object(mapa))
    }

    fn wypisz(&mut self, tekst: &str) -> Result<(), Blad> {
        wypisz_do(tekst, false)
    }

    fn wypisz_blad(&mut self, tekst: &str) -> Result<(), Blad> {
        wypisz_do(tekst, true)
    }

    fn czekanie_na_panel(&mut self) -> Result<f64, Blad> {
        Ok(rdzen::CZEKANIE_NA_PANEL)
    }

    fn sprawdz_nasluch(&mut self, ust: &Value, port: i64) -> Result<(String, String), Blad> {
        rdzen::sprawdz_nasluch(self, ust, port)
    }

    fn tailscale(&mut self) -> Result<rdzen::Tailscale, Blad> {
        rdzen::tailscale(self)
    }

    fn formatuj_czas(&mut self, epoch: i64) -> Result<String, Blad> {
        let czas = Local.timestamp_opt(epoch, 0).single().ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("timestamp out of range: {epoch}"),
            )
        })?;
        Ok(czas.format("%Y-%m-%d %H:%M").to_string())
    }

    fn sciezki(&mut self, dane: &Path) -> Result<rdzen::Sciezki, Blad> {
        let jarvo = system::pathlib(dane.as_os_str());
        let ustawienia = jarvo.join("konfig").join("panel-siec.json");
        let sekret = jarvo.join("konfig").join("panel-siec.sekret");
        let klucze = jarvo.join("wejscie");
        let stan = jarvo.join("state").join("panel-siec.json");
        Ok(rdzen::Sciezki {
            jarvo,
            ustawienia,
            sekret,
            klucze,
            stan,
        })
    }

    fn ustawienia(&mut self, sc: &rdzen::Sciezki) -> Result<Value, Blad> {
        let d = czytaj_slownik(&sc.ustawienia);
        let adres_surowy = str_albo_pusty(d.get("adres"));
        let adres = system::py_strip(&adres_surowy).to_owned();
        let nazwa_surowa = str_albo_pusty(d.get("nazwa"));
        let mut nazwa = system::py_strip(&nazwa_surowa).to_lowercase();
        nazwa = nazwa.trim_end_matches('.').to_owned();
        if !czy_nazwa_poprawna(&nazwa) {
            nazwa.clear();
        }
        let wlaczony = matches!(d.get("wlaczony"), Some(Value::Bool(true))) && czy_adres_poprawny(&adres);
        let https = matches!(d.get("https"), Some(Value::Bool(true))) && !nazwa.is_empty();
        let mut mapa = Map::new();
        mapa.insert("wlaczony".to_owned(), Value::Bool(wlaczony));
        mapa.insert("adres".to_owned(), Value::String(adres));
        mapa.insert("nazwa".to_owned(), Value::String(nazwa));
        mapa.insert("https".to_owned(), Value::Bool(https));
        mapa.insert(
            "kiedy".to_owned(),
            d.get("kiedy").cloned().unwrap_or(Value::Null),
        );
        Ok(Value::Object(mapa))
    }

    fn zapisz_ustawienia(
        &mut self,
        sc: &rdzen::Sciezki,
        wlaczony: bool,
        adres: &str,
        nazwa: &str,
        https: bool,
    ) -> Result<(), Blad> {
        let mut mapa = Map::new();
        mapa.insert("wlaczony".to_owned(), Value::Bool(wlaczony));
        mapa.insert("adres".to_owned(), Value::String(adres.to_owned()));
        mapa.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
        mapa.insert("https".to_owned(), Value::Bool(https));
        mapa.insert(
            "kiedy".to_owned(),
            Value::String(Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()),
        );
        let tresc = format!("{}\n", dumps(&Value::Object(mapa), false, false, Some(2)));
        przenosne::zapisz_atomowo(&sc.ustawienia, tresc.as_bytes(), Some(0o600), 1)
    }

    fn stan(&mut self, sc: &rdzen::Sciezki) -> Result<Value, Blad> {
        Ok(Value::Object(czytaj_slownik(&sc.stan)))
    }

    fn nowy_sekret(&mut self, sc: &rdzen::Sciezki) -> Result<(), Blad> {
        let sekret = format!("{}\n", hex(&losowe_bajty(32)?));
        przenosne::zapisz_atomowo(&sc.sekret, sekret.as_bytes(), Some(0o600), 1)
    }

    fn ma_sekret(&mut self, sc: &rdzen::Sciezki) -> Result<bool, Blad> {
        Ok(czy_sekret_poprawny(&sc.sekret))
    }

    fn wydaj_klucz(&mut self, sc: &rdzen::Sciezki, waznosc: &str) -> Result<(String, i64), Blad> {
        let waznosc = ogranicz_waznosc(waznosc)?;
        fs::create_dir_all(&sc.klucze).map_err(|e| Blad::systemu(e, &sc.klucze))?;
        chron(&sc.klucze)?;
        let teraz = teraz_epoch();
        sprzataj_klucze(&sc.klucze, teraz)?;
        let kod = nowy_kod()?;
        let wygasa = teraz as i64 + waznosc;
        let nazwa_pliku = skrot_klucza(&kod);
        let sciezka = sc.klucze.join(nazwa_pliku.as_str());
        let mut mapa = Map::new();
        mapa.insert("wygasa".to_owned(), Value::Number(wygasa.into()));
        let tresc = dumps(&Value::Object(mapa), false, false, None);
        let mut opcje = fs::OpenOptions::new();
        opcje.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opcje.mode(0o600);
        }
        let mut plik = opcje.open(&sciezka).map_err(|e| Blad::systemu(e, &sciezka))?;
        plik.write_all(tresc.as_bytes())
            .map_err(|e| Blad::systemu(e, &sciezka))?;
        Ok((kod, wygasa))
    }

    fn adres_poprawny(&mut self, adres: &str) -> Result<bool, Blad> {
        Ok(czy_adres_poprawny(adres))
    }

    fn nazwa_poprawna(&mut self, nazwa: &str) -> Result<bool, Blad> {
        Ok(czy_nazwa_poprawna(nazwa))
    }

    fn serve(&mut self, adres: &str, port: i64, wlacz: bool) -> Result<(bool, String), Blad> {
        rdzen::serve(self, adres, port, wlacz)
    }
}

/// Skrót dla `jarvo status`: `null` (JSON), gdy to nie instalacja natywna.
pub fn do_statusu(
    u: &jarvo_rdzen::sciezki::Uklad,
    env: &std::collections::HashMap<String, String>,
) -> Result<serde_json::Value, jarvo_rdzen::Blad> {
    let mut z = Adapter { u, env };
    Ok(rdzen::do_statusu(&mut z, u)?.unwrap_or(Value::Null))
}

/// Wyniki dla `jarvo doctor` (niczego nie zapisują); tryb sieci jest opcjonalny.
pub fn sprawdzenia(u: &Uklad, env: &HashMap<String, String>) -> Result<Vec<Value>, Blad> {
    let mut z = Adapter { u, env };
    rdzen::sprawdzenia(&mut z, u)
}

/// Polecenia `jarvo panel siec …` i `jarvo panel klucz`; `pola` to surowe argumenty argparse.
pub fn polecenie(u: &Uklad, env: &HashMap<String, String>, pola: &Value) -> Result<i32, Blad> {
    let mut z = Adapter { u, env };
    let panel = match pole_napis(pola, "panel_polecenie") {
        Some(x) => Some(x),
        None => {
            let top = pole_napis(pola, "polecenie");
            if top.as_deref().is_some_and(|p| p != "panel") {
                None
            } else if pole_napis(pola, "siec_polecenie").is_some()
                || ["adres", "nazwa", "json", "stan"]
                    .iter()
                    .any(|k| pola.get(*k).is_some())
            {
                Some("siec".to_owned())
            } else if pola.get("waznosc").is_some() {
                Some("klucz".to_owned())
            } else {
                None
            }
        }
    };
    match panel.as_deref() {
        Some("siec") => {
            let podpolecenie = pole_napis(pola, "siec_polecenie");
            match podpolecenie.as_deref() {
                None => rdzen::polecenie_status(&mut z, u, pole_prawda(pola, "json")),
                Some("on") => {
                    let adres = pole_napis(pola, "adres");
                    let nazwa = pole_napis(pola, "nazwa");
                    rdzen::polecenie_on(&mut z, u, adres.as_deref(), nazwa.as_deref())
                }
                Some("off") => rdzen::polecenie_off(&mut z, u),
                Some("status") => rdzen::polecenie_status(&mut z, u, pole_prawda(pola, "json")),
                Some("wyloguj") => rdzen::polecenie_wyloguj(&mut z, u),
                Some("https") => {
                    let stan = pole_napis(pola, "stan").unwrap_or_default();
                    rdzen::polecenie_https(&mut z, u, &stan)
                }
                Some(inne) => Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!("nieznane polecenie panel siec: {inne}"),
                )),
            }
        }
        Some("klucz") => {
            let waznosc = match pola.get("waznosc") {
                None => Some("1h".to_owned()),
                Some(Value::String(s)) => Some(s.clone()),
                Some(Value::Null) => None,
                Some(inne) => Some(tekst_pythona(inne)),
            };
            rdzen::polecenie_klucz(&mut z, u, waznosc.as_deref())
        }
        Some(inne) => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznane polecenie panel: {inne}"),
        )),
        None => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "brak polecenia panel siec/klucz",
        )),
    }
}
