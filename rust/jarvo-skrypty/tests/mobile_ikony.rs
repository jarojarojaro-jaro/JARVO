//! Twórca aplikacji: ikony z logo (kafelek, wielokolorowe, jednobarwne), zrzuty z ograniczonym ruchem i `.gitignore`
//! szablonu. Skrypty działają naprawdę, a gotowe ikony czyta Rust. Ikony potrzebują Node z `sharp` (narzędzia npm
//! floty), bez niego te testy są pomijane.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use jarvo_fundament::przenosne;
use jarvo_fundament::testowe::Katalog;
use jarvo_konwerter::{Opcje, zamien};
use serde_json::Value;

const CZERWONY: &str = "#D4213D";

fn mobile() -> PathBuf {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
    repo.join("profiles/jarvo-mobile")
}

/// `node` bez opcji z otoczenia albo `None`, gdy nie ma go w systemie.
fn node() -> Option<Command> {
    let Some(program) = przenosne::program(OsStr::new("node"), None) else {
        eprintln!("test pominięty: brak node");
        return None;
    };
    let mut cmd = Command::new(program);
    cmd.env_remove("NODE_OPTIONS");
    Some(cmd)
}

/// Uwagi z `ikony.cjs` i katalog gotowych ikon albo `None`, gdy nie ma node lub sharp.
fn ikony(katalog: &Path, nazwa: &str, logo: &str) -> Option<(Vec<String>, PathBuf)> {
    let mut cmd = node()?;
    let plik = katalog.join(format!("{nazwa}.svg"));
    fs::write(&plik, logo).unwrap();
    let out = katalog.join(nazwa);
    cmd.arg(mobile().join("scripts/ikony.cjs"))
        .arg("--out")
        .arg(&out)
        .args(["--kolor", CZERWONY, "--litery", "J", "--logo"])
        .arg(&plik);
    let w = cmd.output().unwrap();
    let stderr = String::from_utf8_lossy(&w.stderr);
    if stderr.contains("Cannot find module 'sharp'") {
        eprintln!("test pominięty: brak sharp");
        return None;
    }
    assert!(w.status.success(), "{stderr}");
    let mut wynik: Value = serde_json::from_slice(&w.stdout).unwrap();
    Some((serde_json::from_value(wynik["uwagi"].take()).unwrap(), out))
}

fn jest(uwagi: &[String], fragment: &str) -> bool {
    uwagi.iter().any(|u| u.contains(fragment))
}

/// Kolory (#RRGGBB) ikony bez kanału alfa w punktach podanych ułamkami szerokości i wysokości.
fn kolory<const N: usize>(plik: &Path, punkty: [(f64, f64); N]) -> [String; N] {
    let png = fs::read(plik).unwrap();
    // nagłówek IHDR: szerokość, wysokość, bity, typ koloru (2 = RGB bez alfy)
    assert_eq!(png[25], 2, "{}", plik.display());
    let wymiar = |od: usize| u32::from_be_bytes(png[od..od + 4].try_into().unwrap()) as usize;
    let (szer, wys) = (wymiar(16), wymiar(20));
    let ppm = zamien(&png, "png", "ppm", &Opcje::default()).unwrap();
    let piksele = &ppm[ppm.len() - szer * wys * 3..];
    let miejsce = |ulamek: f64, bok: usize| (ulamek * (bok - 1) as f64) as usize;
    punkty.map(|(x, y)| {
        let i = (miejsce(y, wys) * szer + miejsce(x, szer)) * 3;
        format!("#{:02X}{:02X}{:02X}", piksele[i], piksele[i + 1], piksele[i + 2])
    })
}

/// Logo z własnym tłem ikony (jak favicon Jarvo) idzie na całą ikonę zamiast białego kwadratu w środku.
#[test]
fn logo_kafelek_na_cala_ikone() {
    let kafel = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="512" height="512">
<rect width="512" height="512" rx="80" fill="{CZERWONY}"/><rect x="150" y="170" width="212" height="172" fill="#F2F1E8"/>
<rect x="200" y="220" width="40" height="70" fill="#B8FF3D"/></svg>"##
    );
    let t = Katalog::nowy();
    let Some((uwagi, out)) = ikony(t.sciezka(), "kafel", &kafel) else {
        return;
    };
    assert!(jest(&uwagi, "gotowy kafelek"), "{uwagi:?}");
    assert!(!jest(&uwagi, "przemalowane"), "{uwagi:?}");
    let ikona = kolory(&out.join("icon.png"), [(0.01, 0.01), (0.5, 0.5), (0.43, 0.49)]);
    assert_eq!(ikona, [CZERWONY, "#F2F1E8", "#B8FF3D"]);
    let tlo = kolory(&out.join("android-icon-background.png"), [(0.5, 0.5)]);
    assert_eq!(tlo, [CZERWONY]);
}

/// Paski ciemnego i jasnego różu: średnio zlewają się z karminowym tłem, ale każdy kolor jest inny niż średnia.
const WIELO: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="400">
<rect x="40" y="40" width="160" height="320" fill="#7A1020"/>
<rect x="200" y="40" width="160" height="320" fill="#F29AA8"/></svg>"##;

#[test]
fn logo_wielokolorowe_nie_jest_przemalowane() {
    let t = Katalog::nowy();
    let Some((uwagi, out)) = ikony(t.sciezka(), "wielo", WIELO) else {
        return;
    };
    assert!(jest(&uwagi, "wielokolorowe"), "{uwagi:?}");
    assert!(!jest(&uwagi, "przemalowane"), "{uwagi:?}");
    let ikona = kolory(&out.join("icon.png"), [(0.4, 0.5), (0.6, 0.5)]);
    assert_eq!(ikona, ["#7A1020", "#F29AA8"], "kolory znaku zostają");
}

const JEDNO: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">
<circle cx="100" cy="100" r="80" fill="#B53949"/></svg>"##;

#[test]
fn logo_jednobarwne_w_kolorze_tla_przemalowane() {
    let t = Katalog::nowy();
    let Some((uwagi, out)) = ikony(t.sciezka(), "jedno", JEDNO) else {
        return;
    };
    assert!(jest(&uwagi, "przemalowane na #FFFFFF"), "{uwagi:?}");
    let ikona = kolory(&out.join("icon.png"), [(0.5, 0.5), (0.02, 0.02)]);
    assert_eq!(ikona, ["#FFFFFF", CZERWONY]);
}

/// Atrapa playwright-core: zamiast obrazu zapisuje w pliku zrzutu ustawienia przeglądarki, w których powstał.
const PLAYWRIGHT: &str = r"
const fs = require('fs');
const dom = { przewijanie: false, tekst: 1, male_cele: [], malych_celow: 0 };
const strona = (kontekst) => ({
  on() {}, goto: async () => null, waitForTimeout: async () => {}, evaluate: async () => dom, close: async () => {},
  screenshot: async ({ path }) => fs.writeFileSync(path, JSON.stringify(kontekst)),
});
module.exports.chromium = { launch: async () => ({
  newContext: async (kontekst) => ({ newPage: async () => strona(kontekst), close: async () => {} }),
  close: async () => {},
}) };
";

/// Animacje wejścia nie mogą trafić na zrzut w połowie (blade karty): każdy zrzut powstaje z „ogranicz ruch”.
#[test]
fn zrzuty_z_ograniczonym_ruchem() {
    let Some(mut cmd) = node() else { return };
    let t = Katalog::nowy();
    let k = t.sciezka();
    let paczka = k.join("node_modules/playwright-core");
    fs::create_dir_all(&paczka).unwrap();
    let atrapa = paczka.join("index.js");
    fs::write(&atrapa, PLAYWRIGHT).unwrap();
    let out = k.join("zrzuty");

    let w = cmd
        .arg(mobile().join("scripts/zrzuty.cjs"))
        .arg("http://127.0.0.1:9")
        .arg(&out)
        .args(["--urzadzenia", "iphone,pixel,ipad"])
        .env("NODE_PATH", k.join("node_modules"))
        .env("CHROME_PATH", &atrapa)
        .output()
        .unwrap();
    assert!(w.status.success(), "{}", String::from_utf8_lossy(&w.stderr));

    for urzadzenie in ["iphone", "pixel", "ipad"] {
        for (motyw, kolory) in [("jasny", "light"), ("ciemny", "dark")] {
            let zrzut = fs::read(out.join(format!("{urzadzenie}-{motyw}/start.png"))).unwrap();
            let kontekst: Value = serde_json::from_slice(&zrzut).unwrap();
            assert_eq!(kontekst["reducedMotion"], "reduce", "{urzadzenie} {motyw}");
            assert_eq!(kontekst["colorScheme"], kolory, "{urzadzenie} {motyw}");
        }
    }
}

/// Git pomija wyniki kontroli, a historia wydań i odrzuceń zostaje w repo aplikacji.
#[test]
fn szablon_nie_wersjonuje_wynikow_kontroli() {
    let t = Katalog::nowy();
    let k = t.sciezka();
    fs::copy(mobile().join("templates/expo-jarvo/.gitignore"), k.join(".gitignore")).unwrap();
    for plik in [
        "out/zrzuty/iphone-jasny/start.png",
        "out/jakosc/sprawdz.json",
        "out/expo-go/index.html",
        "out/wydanie/zgody.json",
        "out/odrzucenia/ANALIZA.md",
    ] {
        let plik = k.join(plik);
        fs::create_dir_all(plik.parent().unwrap()).unwrap();
        fs::write(plik, "x").unwrap();
    }
    // bez ustawień gita z komputera: własne reguły pomijania zmieniłyby wynik
    let git = |argumenty: &[&str]| {
        let w = Command::new("git")
            .args(argumenty)
            .current_dir(k)
            .env("HOME", k)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_CONFIG_GLOBAL")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .output()
            .unwrap();
        assert!(w.status.success(), "{}", String::from_utf8_lossy(&w.stderr));
        String::from_utf8(w.stdout).unwrap()
    };
    git(&["init", "-q"]);
    let spis = git(&["ls-files", "--others", "--exclude-standard"]);
    let wersjonowane: Vec<_> = spis.lines().collect();
    assert_eq!(
        wersjonowane,
        [".gitignore", "out/odrzucenia/ANALIZA.md", "out/wydanie/zgody.json"]
    );
}
