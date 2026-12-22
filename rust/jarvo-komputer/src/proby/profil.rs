//! Testowy styk przeglądarki Komputera (feature `proby`): protokół JSON na stdin/stdout dla testów pytest.
//! Cała logika flag, profilu, pobranych plików, marek i drogi myszy jest w `crate::przegladarka` i
//! `crate::sterownik`; ten plik tylko przekazuje wywołania i dane wstrzyknięte w teście (LINUX, gpu_linux,
//! los, atrapa CDP z niepotwierdzonym ruchem myszy).

use std::collections::HashMap;
use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use jarvo_rdzen::fundament::json::tekst_pythona;
use jarvo_rdzen::komputer_cdp::Przegladarka;
use serde_json::{json, Value};

use crate::przegladarka::{self, OpcjeFlag, Slownik};
use crate::sterownik::{Cel, Okno, Sterownik};

type Blad = (String, String);

fn blad_typu(tekst: impl Into<String>) -> Blad {
    ("TypeError".to_owned(), tekst.into())
}

fn blad_wartosci(tekst: impl Into<String>) -> Blad {
    ("ValueError".to_owned(), tekst.into())
}

fn tekst<'a>(wiadomosc: &'a Value, klucz: &str) -> Result<&'a str, Blad> {
    wiadomosc
        .get(klucz)
        .and_then(Value::as_str)
        .ok_or_else(|| blad_typu(format!("brak tekstu {klucz}")))
}

fn tekst_opcjonalny(wiadomosc: &Value, klucz: &str) -> Result<Option<String>, Blad> {
    match wiadomosc.get(klucz) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        _ => Err(blad_typu(format!("zły tekst {klucz}"))),
    }
}

fn tekst_lub(wiadomosc: &Value, klucz: &str, domyslny: &str) -> String {
    wiadomosc
        .get(klucz)
        .and_then(Value::as_str)
        .unwrap_or(domyslny)
        .to_owned()
}

fn prawda_lub(wiadomosc: &Value, klucz: &str, domyslny: bool) -> bool {
    wiadomosc
        .get(klucz)
        .and_then(Value::as_bool)
        .unwrap_or(domyslny)
}

fn liczba_f64(wiadomosc: &Value, klucz: &str) -> Result<f64, Blad> {
    wiadomosc
        .get(klucz)
        .and_then(Value::as_f64)
        .ok_or_else(|| blad_typu(format!("brak liczby {klucz}")))
}

fn liczba_i64(wiadomosc: &Value, klucz: &str) -> Result<i64, Blad> {
    let v = wiadomosc
        .get(klucz)
        .ok_or_else(|| blad_typu(format!("brak liczby {klucz}")))?;
    if let Some(i) = v.as_i64() {
        return Ok(i);
    }
    if let Some(u) = v.as_u64() {
        return i64::try_from(u).map_err(|_| blad_wartosci("liczba poza zakresem"));
    }
    if let Some(f) = v.as_f64() {
        if f.is_finite() {
            return Ok(f.trunc() as i64);
        }
    }
    Err(blad_typu(format!("zła liczba {klucz}")))
}

fn liczba_u64(wiadomosc: &Value, klucz: &str) -> Result<u64, Blad> {
    let v = wiadomosc
        .get(klucz)
        .ok_or_else(|| blad_typu(format!("brak liczby {klucz}")))?;
    if let Some(u) = v.as_u64() {
        return Ok(u);
    }
    if let Some(i) = v.as_i64() {
        return u64::try_from(i).map_err(|_| blad_wartosci("liczba poza zakresem"));
    }
    Err(blad_typu(format!("zła liczba {klucz}")))
}

fn port_opcjonalny(wiadomosc: &Value, klucz: &str) -> Result<Option<u16>, Blad> {
    match wiadomosc.get(klucz) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let u = v.as_u64().ok_or_else(|| blad_wartosci("zły port"))?;
            u16::try_from(u)
                .map(Some)
                .map_err(|_| blad_wartosci("zły port"))
        }
    }
}

fn punkt_z(v: &Value) -> Result<(f64, f64), Blad> {
    let a = v.as_array().ok_or_else(|| blad_typu("punkt ma być parą"))?;
    if a.len() != 2 {
        return Err(blad_typu("punkt ma być parą"));
    }
    let x = a[0]
        .as_f64()
        .ok_or_else(|| blad_typu("zła współrzędna"))?;
    let y = a[1]
        .as_f64()
        .ok_or_else(|| blad_typu("zła współrzędna"))?;
    Ok((x, y))
}

fn ekran_z(wiadomosc: &Value) -> Result<(f64, f64), Blad> {
    match wiadomosc.get("ekran") {
        None | Some(Value::Null) => Ok(przegladarka::EKRAN),
        Some(Value::Array(a)) if a.len() == 2 => {
            let x = a[0].as_f64().ok_or_else(|| blad_typu("zły ekran"))?;
            let y = a[1].as_f64().ok_or_else(|| blad_typu("zły ekran"))?;
            Ok((x, y))
        }
        _ => Err(blad_typu("zły ekran")),
    }
}

fn cel_z(wiadomosc: &Value) -> Result<Option<Cel>, Blad> {
    match wiadomosc.get("cel") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let a = v.as_array().ok_or_else(|| blad_typu("cel ma być trójką"))?;
            if a.len() != 3 {
                return Err(blad_typu("cel ma być trójką"));
            }
            let sesja = a[0]
                .as_str()
                .ok_or_else(|| blad_typu("zły cel"))?
                .to_owned();
            let indeks = a[1].as_i64().ok_or_else(|| blad_typu("zły cel"))?;
            let ramka = match &a[2] {
                Value::Null => None,
                Value::String(s) => Some(s.clone()),
                _ => return Err(blad_typu("zły cel")),
            };
            Ok(Some((sesja, indeks, ramka)))
        }
    }
}

/// Dopasowanie flag zależnych od wstrzykniętych w teście `LINUX` i `gpu_linux` do wyniku
/// `przegladarka::flagi` (produkcja czyta stałą `LINUX` i funkcję `gpu_linux` bez parametrów).
fn dostosuj_flagi(lista: &mut Vec<String>, opcje: &OpcjeFlag<'_>, linux: bool, gpu: bool) {
    let ma_kat = lista.iter().any(|x| x == "--use-gl=angle");
    let chce_kat = linux && !opcje.emulacja && !opcje.okno && gpu;
    if chce_kat && !ma_kat {
        let pozycja = lista
            .iter()
            .position(|x| x.starts_with("--blink-settings="))
            .map(|i| i + 1)
            .unwrap_or_else(|| {
                lista
                    .iter()
                    .position(|x| {
                        x.starts_with("--user-agent=")
                            || x == "--disable-gpu"
                            || x == "--use-mock-keychain"
                            || x == "--password-store=basic"
                            || x == "--no-sandbox"
                            || x == "about:blank"
                    })
                    .unwrap_or(lista.len())
            });
        lista.insert(pozycja, "--use-gl=angle".to_owned());
        lista.insert(pozycja + 1, "--use-angle=gl-egl".to_owned());
    } else if !chce_kat && ma_kat {
        lista.retain(|x| x != "--use-gl=angle" && x != "--use-angle=gl-egl");
    }
    let ma_store = lista.iter().any(|x| x == "--password-store=basic");
    if linux && !ma_store {
        let pozycja = lista
            .iter()
            .position(|x| x == "--no-sandbox")
            .or_else(|| lista.iter().position(|x| x == "about:blank"))
            .unwrap_or(lista.len());
        lista.insert(pozycja, "--password-store=basic".to_owned());
    } else if !linux && ma_store {
        lista.retain(|x| x != "--password-store=basic");
    }
}

fn obsluz_flagi(wiadomosc: &Value) -> Result<Value, Blad> {
    let profil = PathBuf::from(tekst(wiadomosc, "profil")?);
    let port_proxy = port_opcjonalny(wiadomosc, "port_proxy")?;
    let okno = prawda_lub(wiadomosc, "okno", false);
    let ekran = ekran_z(wiadomosc)?;
    let bez_piaskownicy = prawda_lub(wiadomosc, "bez_piaskownicy", false);
    let jezyk = tekst_lub(wiadomosc, "jezyk", "pl");
    let emulacja = prawda_lub(wiadomosc, "emulacja", false);
    let program = tekst_opcjonalny(wiadomosc, "program")?.map(PathBuf::from);
    let linux_wstrzykniete = wiadomosc.get("linux").and_then(Value::as_bool);
    let gpu_wstrzykniete = wiadomosc.get("gpu").and_then(Value::as_bool);
    let opcje = OpcjeFlag {
        profil: profil.as_path(),
        port_proxy,
        okno,
        ekran,
        bez_piaskownicy,
        jezyk: &jezyk,
        emulacja,
        program: program.as_deref(),
    };
    let mut lista = przegladarka::flagi(&opcje);
    let real_linux = przegladarka::LINUX;
    let linux = linux_wstrzykniete.unwrap_or(real_linux);
    let real_gpu = if real_linux && !opcje.emulacja && !opcje.okno {
        przegladarka::gpu_linux()
    } else {
        false
    };
    let gpu = gpu_wstrzykniete.unwrap_or(real_gpu);
    if linux != real_linux || gpu != real_gpu {
        dostosuj_flagi(&mut lista, &opcje, linux, gpu);
    }
    Ok(json!(lista))
}

fn obsluz_program(wiadomosc: &Value) -> Result<Value, Blad> {
    let env = match wiadomosc.get("env") {
        None | Some(Value::Null) => None,
        Some(Value::Object(mapa)) => {
            let mut wynik: HashMap<String, String> = HashMap::new();
            for (klucz, wartosc) in mapa {
                let tekst = match wartosc {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    inne => tekst_pythona(inne),
                };
                wynik.insert(klucz.clone(), tekst);
            }
            Some(wynik)
        }
        Some(_) => return Err(blad_typu("env ma być słownikiem")),
    };
    let ustawienia = wiadomosc.get("ustawienia").filter(|v| !v.is_null());
    let wynik = if let Some(slownik) = env.as_ref() {
        let otoczenie = Slownik(slownik);
        let ot: &dyn jarvo_rdzen::otoczenie::Otoczenie = &otoczenie;
        przegladarka::program(Some(ot), ustawienia)
    } else {
        przegladarka::program(None, ustawienia)
    };
    Ok(match wynik {
        Some(s) => Value::String(s),
        None => Value::Null,
    })
}

#[derive(Debug)]
struct Los {
    stan: u64,
}

impl Los {
    fn nowy(stan: u64) -> Self {
        Self { stan }
    }

    fn uniform(&mut self, a: f64, b: f64) -> f64 {
        self.stan = self.stan.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.stan;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        let u = (z >> 11) as f64 / ((1u64 << 53) as f64);
        a + (b - a) * u
    }
}

fn seed_z(wiadomosc: &Value) -> Result<Option<u64>, Blad> {
    match wiadomosc.get("seed") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            if let Some(u) = v.as_u64() {
                Ok(Some(u))
            } else if let Some(i) = v.as_i64() {
                Ok(Some(i as u64))
            } else {
                Err(blad_typu("zły seed"))
            }
        }
    }
}

fn obsluz_droga(wiadomosc: &Value) -> Result<Value, Blad> {
    let a = punkt_z(wiadomosc.get("a").unwrap_or(&Value::Null))?;
    let b = punkt_z(wiadomosc.get("b").unwrap_or(&Value::Null))?;
    let seed = seed_z(wiadomosc)?;
    let (droga, stan) = match seed {
        Some(seed) => {
            let mut rng = Los::nowy(seed);
            let droga = {
                let mut los = |lo: f64, hi: f64| rng.uniform(lo, hi);
                crate::sterownik::droga_myszy_z(a, b, &mut los)
            };
            (droga, Some(rng.stan))
        }
        None => (crate::sterownik::droga_myszy(a, b), None),
    };
    let punkty: Vec<Value> = droga
        .into_iter()
        .map(|(x, y, p)| json!([x, y, p]))
        .collect();
    Ok(json!({"punkty": punkty, "stan": stan}))
}

static LICZNIK_ZDARZEN: AtomicU64 = AtomicU64::new(1);

fn sciezka_zdarzen() -> PathBuf {
    let numer = LICZNIK_ZDARZEN.fetch_add(1, Ordering::SeqCst);
    let czas = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "jarvo-proba-profil-{}-{}-{}.jsonl",
        std::process::id(),
        numer,
        czas
    ))
}

fn wczytaj_zdarzenia(sciezka: &Path) -> Vec<Value> {
    let Ok(tekst) = fs::read_to_string(sciezka) else {
        return Vec::new();
    };
    tekst
        .lines()
        .filter_map(|linia| serde_json::from_str::<Value>(linia).ok())
        .collect()
}

fn wyslij_cdp(pisz: &mut fs::File, wiadomosc: &Value) -> bool {
    let Ok(tekst) = serde_json::to_string(wiadomosc) else {
        return false;
    };
    let mut dane = tekst.into_bytes();
    dane.push(0);
    pisz.write_all(&dane).is_ok() && pisz.flush().is_ok()
}

#[cfg(unix)]
fn uchwyty_cdp() -> Option<(fs::File, fs::File)> {
    use std::os::unix::io::FromRawFd;
    // SAFETY: deskryptor 3 (polecenia od rodzica) ustawia Przegladarka::start w potoku CDP dziecka.
    let czyt = unsafe { fs::File::from_raw_fd(3) };
    // SAFETY: deskryptor 4 (odpowiedzi do rodzica) ustawia Przegladarka::start w potoku CDP dziecka.
    let pisz = unsafe { fs::File::from_raw_fd(4) };
    Some((czyt, pisz))
}

#[cfg(windows)]
fn uchwyty_cdp() -> Option<(fs::File, fs::File)> {
    use std::os::windows::io::FromRawHandle;
    for argument in std::env::args().skip(1) {
        let Some(wartosc) = argument.strip_prefix("--remote-debugging-io-pipes=") else {
            continue;
        };
        let (r, w) = wartosc.split_once(',')?;
        let r: usize = r.parse().ok()?;
        let w: usize = w.parse().ok()?;
        // SAFETY: uchwyty potoku CDP przekazane przez uruchom_windows należą do tego procesu.
        let czyt = unsafe { fs::File::from_raw_handle(r as *mut std::ffi::c_void) };
        // SAFETY: uchwyt zapisu potoku CDP przekazany przez uruchom_windows należy do tego procesu.
        let pisz = unsafe { fs::File::from_raw_handle(w as *mut std::ffi::c_void) };
        return Some((czyt, pisz));
    }
    None
}

fn atrapa_cdp() -> i32 {
    let Some((mut czyt, mut pisz)) = uchwyty_cdp() else {
        return 1;
    };
    let sciezka = std::env::var_os("JARVO_PROBA_PROFIL_ZDARZENIA").map(PathBuf::from);
    let mut plik = sciezka.as_ref().and_then(|p| {
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(p)
            .ok()
    });
    let mut bufor: Vec<u8> = Vec::new();
    let mut kawalek = [0u8; 8192];
    loop {
        let ile = match czyt.read(&mut kawalek) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        bufor.extend_from_slice(&kawalek[..ile]);
        while let Some(poz) = bufor.iter().position(|&b| b == 0) {
            let linia: Vec<u8> = bufor.drain(..=poz).collect();
            let linia = &linia[..linia.len().saturating_sub(1)];
            let Ok(wiadomosc) = serde_json::from_slice::<Value>(linia) else {
                continue;
            };
            let id = wiadomosc.get("id").cloned();
            let metoda = wiadomosc
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("");
            let params = wiadomosc.get("params").cloned().unwrap_or(Value::Null);
            if metoda == "Input.dispatchMouseEvent" {
                if let Some(plik) = plik.as_mut() {
                    let typ = params.get("type").cloned().unwrap_or(Value::Null);
                    let x = params.get("x").cloned().unwrap_or(Value::Null);
                    let y = params.get("y").cloned().unwrap_or(Value::Null);
                    if let Ok(tekst) = serde_json::to_string(&json!([typ, x, y])) {
                        let _ = plik.write_all(tekst.as_bytes());
                        let _ = plik.write_all(b"\n");
                        let _ = plik.flush();
                    }
                }
            }
            if metoda == "Browser.close" {
                if let Some(id) = id.clone() {
                    wyslij_cdp(&mut pisz, &json!({"id": id, "result": {}}));
                }
                return 0;
            }
            let typ = params.get("type").and_then(Value::as_str).unwrap_or("");
            if metoda == "Input.dispatchMouseEvent" && typ == "mouseMoved" {
                continue;
            }
            if let Some(id) = id {
                wyslij_cdp(&mut pisz, &json!({"id": id, "result": {}}));
            }
        }
    }
    0
}

fn obsluz_sterownik_mysz(wiadomosc: &Value) -> Result<Value, Blad> {
    let pobrane = PathBuf::from(tekst(wiadomosc, "pobrane")?);
    let okno_w = wiadomosc.get("okno").ok_or_else(|| blad_typu("brak okna"))?;
    let nr = liczba_u64(okno_w, "nr")?;
    let target_id = tekst(okno_w, "target_id")?.to_owned();
    let sesja = tekst(okno_w, "sesja")?.to_owned();
    let mysz = match okno_w.get("mysz") {
        None | Some(Value::Null) => None,
        Some(v) => Some(punkt_z(v)?),
    };
    let x = liczba_f64(wiadomosc, "x")?;
    let y = liczba_f64(wiadomosc, "y")?;
    let przycisk = tekst_lub(wiadomosc, "przycisk", "left");
    let klikniecia = wiadomosc
        .get("klikniecia")
        .map(|_| liczba_i64(wiadomosc, "klikniecia"))
        .transpose()?
        .unwrap_or(1);
    let mody = wiadomosc
        .get("mody")
        .map(|_| liczba_i64(wiadomosc, "mody"))
        .transpose()?
        .unwrap_or(0);
    let cel = cel_z(wiadomosc)?;
    let sciezka = sciezka_zdarzen();
    let _ = fs::File::create(&sciezka);
    let program = std::env::current_exe()
        .map_err(|e| ("RuntimeError".to_owned(), format!("current_exe: {e}")))?;
    let mut env: Vec<(String, String)> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    env.retain(|(k, _)| {
        k.as_str() != "JARVO_PROBA_PROFIL_CDP" && k.as_str() != "JARVO_PROBA_PROFIL_ZDARZENIA"
    });
    env.push(("JARVO_PROBA_PROFIL_CDP".to_owned(), "1".to_owned()));
    env.push((
        "JARVO_PROBA_PROFIL_ZDARZENIA".to_owned(),
        sciezka.to_string_lossy().into_owned(),
    ));
    let b = Arc::new(Przegladarka::new());
    let argumenty = vec!["proba-profil".to_owned()];
    let program_tekst = program.to_string_lossy().into_owned();
    if let Err(e) = b.start(
        &program_tekst,
        &argumenty,
        &[],
        &env,
        None,
        &mut || Ok(()),
    ) {
        let _ = fs::remove_file(&sciezka);
        return Err(("RuntimeError".to_owned(), format!("atrapa CDP: {e}")));
    }
    let sterownik = Sterownik::nowy(b.clone(), pobrane, true, None, None, None, None, None);
    let okno = Okno::nowy(nr, target_id, sesja);
    {
        let mut dane = okno.stan();
        dane.mysz = mysz;
    }
    let wynik = sterownik.mysz(&okno, x, y, &przycisk, klikniecia, mody, cel.as_ref());
    let mysz_po = okno.stan().mysz;
    let zdarzenia = wczytaj_zdarzenia(&sciezka);
    let _ = b.zamknij(2.0, &mut || Ok(()));
    if let Some(proces) = b.proces() {
        if proces.poll().ok().flatten().is_none() {
            let _ = proces.kill();
            let _ = proces.wait(Some(1.0), &mut || Ok(()));
        }
    }
    let _ = fs::remove_file(&sciezka);
    match wynik {
        Ok(()) => {
            let mysz_json = match mysz_po {
                Some((mx, my)) => json!([mx, my]),
                None => Value::Null,
            };
            Ok(json!({"mysz": mysz_json, "zdarzenia": zdarzenia}))
        }
        Err(e) => Err((
            "RuntimeError".to_owned(),
            format!("{}: {}", e.kod, e.tekst),
        )),
    }
}

fn wyslij_linie(stdout: &mut io::Stdout, wiadomosc: &Value) {
    let Ok(tekst) = serde_json::to_string(wiadomosc) else {
        return;
    };
    let _ = stdout.write_all(tekst.as_bytes());
    let _ = stdout.write_all(b"\n");
    let _ = stdout.flush();
}

fn obsluz(op: &str, wiadomosc: &Value) -> Result<Value, Blad> {
    match op {
        "stale" => Ok(json!({
            "LINUX": przegladarka::LINUX,
            "WINDOWS": przegladarka::WINDOWS,
            "MACOS": przegladarka::MACOS,
            "MYSZ_W_TLE": przegladarka::MYSZ_W_TLE,
            "EKRAN": [przegladarka::EKRAN.0, przegladarka::EKRAN.1],
            "CZAS_RUCHU": crate::sterownik::CZAS_RUCHU,
        })),
        "gpu_linux" => Ok(json!(przegladarka::gpu_linux())),
        "flagi" => obsluz_flagi(wiadomosc),
        "user_agent" => {
            let program = tekst_opcjonalny(wiadomosc, "program")?.map(PathBuf::from);
            let wynik = przegladarka::user_agent(program.as_deref());
            Ok(match wynik {
                Some(s) => Value::String(s),
                None => Value::Null,
            })
        }
        "przygotuj_profil" => {
            let profil = PathBuf::from(tekst(wiadomosc, "profil")?);
            let pobrane = PathBuf::from(tekst(wiadomosc, "pobrane")?);
            match przegladarka::przygotuj_profil(&profil, &pobrane) {
                Ok(()) => Ok(Value::Null),
                Err(e) => Err(("OSError".to_owned(), e.to_string())),
            }
        }
        "wykonywalny" => Ok(json!(przegladarka::wykonywalny(tekst(wiadomosc, "nazwa")?))),
        "bezpieczna_nazwa" => {
            let nazwa = tekst(wiadomosc, "nazwa")?;
            let katalog = PathBuf::from(tekst(wiadomosc, "katalog")?);
            Ok(Value::String(przegladarka::bezpieczna_nazwa(
                nazwa, &katalog,
            )))
        }
        "program" => obsluz_program(wiadomosc),
        "x64_w_emulacji" => {
            let program = PathBuf::from(tekst(wiadomosc, "program")?);
            let maszyna = tekst_lub(wiadomosc, "maszyna", "");
            Ok(json!(przegladarka::x64_w_emulacji(&program, &maszyna)))
        }
        "marki_chromium" => {
            let pelna = tekst(wiadomosc, "pelna")?;
            let marka = tekst_opcjonalny(wiadomosc, "marka")?;
            let (krotkie, pelne) = crate::sterownik::marki_chromium(pelna, marka.as_deref());
            Ok(json!([krotkie, pelne]))
        }
        "droga_myszy" => obsluz_droga(wiadomosc),
        "sterownik_mysz" => obsluz_sterownik_mysz(wiadomosc),
        _ => Err(blad_wartosci(format!("nieznana operacja {op}"))),
    }
}

pub(crate) fn main() -> i32 {
    if std::env::var("JARVO_PROBA_PROFIL_CDP").ok().as_deref() == Some("1") {
        return atrapa_cdp();
    }
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    for linia in stdin.lock().lines() {
        let Ok(linia) = linia else {
            break;
        };
        if linia.trim().is_empty() {
            continue;
        }
        let Ok(wiadomosc) = serde_json::from_str::<Value>(&linia) else {
            continue;
        };
        let typ = wiadomosc.get("typ").and_then(Value::as_str).unwrap_or("");
        if typ != "zadanie" {
            continue;
        }
        let id = wiadomosc.get("id").cloned().unwrap_or(Value::Null);
        let op = wiadomosc.get("op").and_then(Value::as_str).unwrap_or("");
        if op == "koniec" {
            wyslij_linie(
                &mut stdout,
                &json!({"typ": "odpowiedz", "id": id, "wynik": null}),
            );
            break;
        }
        match obsluz(op, &wiadomosc) {
            Ok(wynik) => wyslij_linie(
                &mut stdout,
                &json!({"typ": "odpowiedz", "id": id, "wynik": wynik}),
            ),
            Err((rodzaj, tekst)) => wyslij_linie(
                &mut stdout,
                &json!({"typ": "blad", "id": id, "rodzaj": rodzaj, "tekst": tekst}),
            ),
        }
    }
    0
}
