use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{tekst_pythona, typ_pythona};
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::system;
use jarvo_logika_instalacji::srodowisko;

/// Katalog kodu Jarva, z którego działa ta binarka (odpowiednik `APP` z modułów Pythona): najbliższy katalog nad
/// programem z `branding/powloka.json`, `fleet.yaml`, `jarvo skrypt build` albo `jarvo/start.py`.
pub(crate) fn app_domyslny() -> PathBuf {
    let argv0 = std::env::args_os().next().unwrap_or_default();
    let z_argv = if Path::new(&argv0).components().count() > 1 {
        Some(argv0)
    } else {
        system::ktory(&argv0, None)
    };
    let program = z_argv
        .and_then(|p| system::abspath(&p).ok())
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_default();
    if let Some(k) = program.ancestors().skip(1).find(|k| {
        k.join("vendor").join("natywne.lock.json").is_file()
            || k.join("scripts").join("build.py").is_file()
            || k.join("jarvo").join("start.py").is_file()
            || k.join("branding").join("patch_dashboard.py").is_file()
            || k.join("branding").join("powloka.json").is_file()
            || k.join("fleet.yaml").is_file()
    }) {
        return k.to_path_buf();
    }
    if let Some(k) = program.parent()
        && !k.as_os_str().is_empty()
    {
        return k.to_path_buf();
    }
    std::env::current_dir().unwrap_or_default()
}

/// Kod aktywnej wersji Jarva z `current.json` (`app`), a bez niego katalog programu.
pub(crate) fn app_kodu(u: &Uklad) -> PathBuf {
    let biez = srodowisko::biezace(u);
    if let Some(Value::String(app)) = biez.get("app")
        && !app.is_empty()
    {
        let katalog = system::pathlib(Path::new(app.as_str()).as_os_str());
        if katalog.is_dir() {
            return katalog;
        }
    }
    app_domyslny()
}

/// `print(linia)` dla domyślnego logu modułów floty i Hermesa.
pub(crate) fn pisz_linie(linia: &str) -> Result<(), Blad> {
    let mut out = io::stdout().lock();
    writeln!(out, "{linia}").map_err(Blad::bez_sciezki)
}

fn wartosc_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        inne => tekst_pythona(inne),
    }
}

fn elementy_elementu(element: &Value) -> Result<Vec<Value>, Blad> {
    match element {
        Value::Array(lista) => Ok(lista.clone()),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        Value::Object(mapa) => Ok(mapa.keys().cloned().map(Value::String).collect()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

fn dodaj_par(pary: &mut Vec<(String, Value)>, klucz: String, wartosc: Value) {
    if let Some((_, v)) = pary.iter_mut().find(|(k, _)| *k == klucz) {
        *v = wartosc;
    } else {
        pary.push((klucz, wartosc));
    }
}

/// `dict(env)` i `{str(k): str(v) ...}` z `flota._env`: pary w kolejności słownika, wartości jako napisy.
pub(crate) fn env_z_wartosci(env: &Value) -> Result<Vec<(String, String)>, Blad> {
    let mut pary: Vec<(String, Value)> = Vec::new();
    match env {
        Value::Object(mapa) => {
            for (k, v) in mapa {
                dodaj_par(&mut pary, k.clone(), v.clone());
            }
        }
        Value::Array(lista) => {
            for (i, element) in lista.iter().enumerate() {
                let para = elementy_elementu(element)?;
                if para.len() != 2 {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        format!(
                            "dictionary update sequence element #{i} has length {}; 2 is required",
                            para.len()
                        ),
                    ));
                }
                dodaj_par(&mut pary, wartosc_str(&para[0]), para[1].clone());
            }
        }
        Value::String(s) => {
            for (i, znak) in s.chars().enumerate() {
                let element = Value::String(znak.to_string());
                let para = elementy_elementu(&element)?;
                if para.len() != 2 {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        format!(
                            "dictionary update sequence element #{i} has length {}; 2 is required",
                            para.len()
                        ),
                    ));
                }
                dodaj_par(&mut pary, wartosc_str(&para[0]), para[1].clone());
            }
        }
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            ));
        }
    }
    Ok(pary.into_iter().map(|(k, v)| (k, wartosc_str(&v))).collect())
}

/// Słownik środowiska dla `hermes._env_cli`: `env.items()` z Pythona.
pub(crate) fn env_mapa_z_wartosci(env: &Value) -> Result<Map<String, Value>, Blad> {
    match env {
        Value::Object(mapa) => Ok(mapa.clone()),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'items'", typ_pythona(inne)),
        )),
    }
}

fn wypelnij_losowe(bajty: &mut [u8]) -> Result<(), String> {
    if bajty.is_empty() {
        return Ok(());
    }
    #[cfg(unix)]
    {
        use std::fs::File;
        use std::io::Read;

        let mut plik = File::open("/dev/urandom").map_err(|e| e.to_string())?;
        plik.read_exact(bajty).map_err(|e| e.to_string())
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};

        let mut od = 0usize;
        while od < bajty.len() {
            let porcja = (bajty.len() - od).min(u32::MAX as usize) as u32;
            // SAFETY: bufor wskazuje zapisywalną porcję pamięci, BCryptGenRandom wypełnia ją losowymi bajtami.
            let status = unsafe {
                BCryptGenRandom(
                    std::ptr::null_mut(),
                    bajty[od..].as_mut_ptr(),
                    porcja,
                    BCRYPT_USE_SYSTEM_PREFERRED_RNG,
                )
            };
            if status < 0 {
                return Err(format!("BCryptGenRandom: 0x{:08x}", status as u32));
            }
            od += porcja as usize;
        }
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = bajty;
        Err("brak źródła losowych bajtów".to_owned())
    }
}

/// `secrets.token_hex(n)` z systemowego generatora losowego.
pub(crate) fn losowy_hex(n: usize) -> Result<String, Blad> {
    let mut bajty = vec![0u8; n];
    wypelnij_losowe(&mut bajty).map_err(|tekst| Blad::komunikat(Rodzaj::System, tekst))?;
    Ok(jarvo_fundament::skrot::hex(&bajty))
}
