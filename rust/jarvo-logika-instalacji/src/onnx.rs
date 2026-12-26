//! Wybór biblioteki ONNX Runtime dla programów w Ruście: usługi wektorów, maski osoby i wykrywania twarzy.
//!
//! Biblioteka jest w pakiecie `onnxruntime` venvów Jarva. Na Windows arm64 venvy stoją na Pythonie x64, a programy są
//! arm64, więc manifest ma dla nich osobne narzędzie z biblioteką arm64.

use std::path::{Path, PathBuf};

use serde_json::Value;

use jarvo_fundament::otoczenie::Proces;
use jarvo_fundament::sciezka::zlacz_wiele;
use jarvo_fundament::sciezki;
use jarvo_fundament::wspolne::{
    dodaj_venvy_z_narzedzia, katalog_bazowego_pythona, katalogi_site_packages, venv_z_pythona, znajdz_biblioteki_w,
};

use crate::srodowisko::narzedzia_stanu;

/// Narzędzie z manifestu z biblioteką arm64, instalowane tylko na Windows arm64.
pub(crate) const WINDOWS_ARM64: &str = "onnxruntime-windows-arm64";

/// Biblioteka i dodatkowe katalogi, w których Windows szuka jej zależności.
pub(crate) type Kandydat = (PathBuf, Vec<PathBuf>);

fn z_narzedzia(spis: &Value) -> Option<PathBuf> {
    let katalog = spis.get(WINDOWS_ARM64)?.get("katalog")?.as_str()?;
    (!katalog.is_empty()).then(|| zlacz_wiele(Path::new(katalog), &["capi", "onnxruntime.dll"]))
}

/// Biblioteki do wypróbowania po kolei. Gdy któryś ze `spisy` (narzedzia.json) ma narzędzie z biblioteką arm64, to
/// tylko ona: biblioteki x64 z `venvy` nie załadują się do programu arm64.
pub(crate) fn biblioteki(spisy: &[Value], venvy: &[PathBuf]) -> Vec<Kandydat> {
    if let Some(biblioteka) = spisy.iter().find_map(z_narzedzia) {
        return vec![(biblioteka, Vec::new())];
    }
    let mut wynik = Vec::new();
    for venv in venvy {
        let mut dodatkowe = Vec::new();
        if let Some(baza) = katalog_bazowego_pythona(venv) {
            dodatkowe.push(baza);
        }
        #[cfg(windows)]
        dodatkowe.push(venv.join("Scripts"));
        for sp in katalogi_site_packages(venv) {
            for kat in [sp.join("onnxruntime").join("capi"), sp.join("onnxruntime")] {
                for lib in znajdz_biblioteki_w(&kat) {
                    wynik.push((lib, dodatkowe.clone()));
                }
            }
        }
    }
    wynik
}

/// `biblioteki` instalacji, w której działa ten proces: venvy ze zmiennych środowiska, z narzedzia.json i z katalogu
/// programu.
pub fn kandydaci() -> Vec<Kandydat> {
    let mut venvy: Vec<PathBuf> = Vec::new();
    for zmienna in [
        "JARVO_TOOLS_PYTHON",
        "JARVO_OCR_PYTHON",
        "JARVO_LEMO_WAKE_PYTHON",
        "JARVO_REMBG_PYTHON",
    ] {
        if let Some(v) = std::env::var_os(zmienna).filter(|v| !v.is_empty())
            && let Some(venv) = venv_z_pythona(Path::new(&v))
        {
            venvy.push(venv);
        }
    }
    let mut instalacje: Vec<(PathBuf, PathBuf)> = Vec::new();
    if let Ok(u) = sciezki::uklad(&Proces) {
        instalacje.push((u.stan, u.program));
    }
    for (zmienna, glebokosc) in [("JARVO_DATA_DIR", 2usize), ("HERMES_HOME", 1usize)] {
        if let Some(v) = std::env::var_os(zmienna).filter(|v| !v.is_empty())
            && let Some(root) = Path::new(&v).ancestors().nth(glebokosc)
            && !root.as_os_str().is_empty()
        {
            instalacje.push((root.join("stan"), root.join("program")));
        }
    }
    let mut spisy = Vec::new();
    for (stan, program) in instalacje {
        let spis = narzedzia_stanu(&stan);
        dodaj_venvy_z_narzedzia(&spis, &mut venvy);
        spisy.push(spis);
        if let Ok(rd) = std::fs::read_dir(program.join("venvs")) {
            venvy.extend(rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
        }
    }
    venvy.extend(
        [
            "/opt/jarvo/venv",
            "/opt/jarvo/venvs/narzedzia",
            "/opt/jarvo/venvs/ocr",
            "/opt/jarvo/venvs/lemo-wake",
            "/opt/jarvo/venvs/rembg",
        ]
        .map(PathBuf::from),
    );
    let mut rozne: Vec<PathBuf> = Vec::with_capacity(venvy.len());
    for venv in venvy {
        if !rozne.contains(&venv) {
            rozne.push(venv);
        }
    }
    biblioteki(&spisy, &rozne)
}

/// Pusta biblioteka tej platformy w układzie pakietu `onnxruntime` w `venv`.
#[cfg(test)]
pub(crate) fn atrapa_w_venvie(venv: &Path) -> PathBuf {
    let (lib, plik) = if sciezki::WINDOWS {
        (venv.join("Lib"), "onnxruntime.dll")
    } else if cfg!(target_os = "macos") {
        (venv.join("lib").join("python3.12"), "libonnxruntime.1.29.0.dylib")
    } else {
        (venv.join("lib").join("python3.12"), "libonnxruntime.so.1.29.0")
    };
    let capi = lib.join("site-packages").join("onnxruntime").join("capi");
    std::fs::create_dir_all(&capi).unwrap();
    std::fs::write(capi.join("libonnxruntime_providers_shared.so"), "").unwrap();
    let biblioteka = capi.join(plik);
    std::fs::write(&biblioteka, "").unwrap();
    biblioteka
}

#[cfg(test)]
mod testy {
    use super::*;

    use serde_json::json;

    use crate::manifest;
    use jarvo_fundament::testowe::Katalog;

    #[test]
    fn narzedzie_arm64_tylko_dla_windows_arm64() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        let narzedzia = manifest::wczytaj(&repo).unwrap();
        for platforma in sciezki::PLATFORMY {
            assert_eq!(
                manifest::plik(&narzedzia, WINDOWS_ARM64, platforma).is_ok(),
                platforma == "windows-arm64",
                "{platforma}"
            );
        }
    }

    #[test]
    fn biblioteka_arm64_zamiast_bibliotek_z_venvow() {
        let t = Katalog::nowy();
        let venv = t.sciezka().join("venv");
        let z_venvu = atrapa_w_venvie(&venv);
        let venvy = [venv];
        let bez_narzedzia = [json!({}), json!({"uv": {"katalog": "uv"}})];
        assert_eq!(biblioteki(&bez_narzedzia, &venvy)[0].0, z_venvu);

        let narzedzie = t.sciezka().join(WINDOWS_ARM64);
        let spisy = [json!({}), json!({WINDOWS_ARM64: {"katalog": narzedzie}})];
        assert_eq!(
            biblioteki(&spisy, &venvy),
            vec![(narzedzie.join("capi").join("onnxruntime.dll"), Vec::new())]
        );
    }
}
