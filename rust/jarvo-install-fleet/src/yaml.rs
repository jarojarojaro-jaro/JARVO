//! YAML dla plików konfiguracji Hermesa i palet motywów: wczytywanie i zapis wspólnym kodem `jarvo_build::yaml`.

use std::path::Path;

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::przenosne;

/// Wczytuje YAML z tekstu (jak `yaml.safe_load` / `ruamel.yaml.YAML().load`).
pub(crate) fn wczytaj(tekst: &str) -> Result<Value, Blad> {
    jarvo_build::yaml::parsuj(tekst).map_err(|e| {
        let komunikat = match e.komunikat.as_str() {
            "niezamknięta kolekcja YAML" => "nie domknięta kolekcja YAML",
            "niezamknięta lista YAML" => "nie domknięta lista YAML",
            "niezamknięta mapa YAML" => "nie domknięta mapa YAML",
            "niezamknięty cudzysłów w YAML" => "nie domknięty napis w cudzysłowie",
            "brak przecinka w liście YAML" => "brak przecinka albo nawiasu w liście YAML",
            "brak przecinka w mapie YAML" => "brak przecinka albo klamry w mapie YAML",
            inny => inny,
        };
        Blad::komunikat(Rodzaj::ZlaWartosc, komunikat)
    })
}

/// Wczytuje plik YAML; brak pliku i pusty dokument dają `None` (jak `load()` zwracające `None`).
pub(crate) fn wczytaj_plik(plik: &Path) -> Result<Option<Value>, Blad> {
    if !plik.is_file() {
        return Ok(None);
    }
    let tekst = przenosne::czytaj_tekst(plik, przenosne::Kodowanie::Utf8, 10)?;
    let wartosc = wczytaj(&tekst)?;
    if wartosc.is_null() { Ok(None) } else { Ok(Some(wartosc)) }
}

/// Wczytuje plik YAML jako mapę; brak, pusty albo nie-mapa dają pustą mapę (jak `self.yaml(plik)` w instalatorze).
pub(crate) fn wczytaj_mape(plik: &Path) -> Result<Map<String, Value>, Blad> {
    match wczytaj_plik(plik)? {
        Some(Value::Object(m)) => Ok(m),
        _ => Ok(Map::new()),
    }
}

/// Zapis w układzie ruamel.yaml/PyYAML, każdy napis w jednym wierszu.
pub(crate) fn dump(v: &Value) -> String {
    jarvo_build::yaml::dump_bez_lamania(v)
}

/// Zapis YAML z LF, atomowo i tylko gdy treść się zmieniła (`_zapis_yaml_lf` instalatora: tryb 0600).
pub(crate) fn zapisz_lf(plik: &Path, v: &Value) -> Result<bool, Blad> {
    let tekst = dump(v);
    if let Ok(dane) = std::fs::read(plik)
        && dane == tekst.as_bytes()
    {
        return Ok(false);
    }
    przenosne::zapisz_atomowo(plik, tekst.as_bytes(), None, 20)?;
    Ok(true)
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    #[test]
    fn wczytuje_kotwice_i_merge_wspolnym_czytnikiem() {
        let v = wczytaj("baza: &b {a: 1}\ndziecko: {<<: *b, b: 2}\n").unwrap();
        assert_eq!(v, json!({"baza": {"a": 1}, "dziecko": {"a": 1, "b": 2}}));
    }

    #[test]
    fn zachowuje_komunikaty_bledow_czytnika() {
        let blad = wczytaj("a: [1, 2\n").unwrap_err();
        assert_eq!(blad.to_string(), "nie domknięta kolekcja YAML");
        let blad = wczytaj("a: 'x\n").unwrap_err();
        assert_eq!(blad.to_string(), "nie domknięty napis w cudzysłowie");
    }

    #[test]
    fn zapis_cytuje_dwukropek_ze_spacja_i_wielowiersz() {
        let fragment = concat!(
            "Rozmawiam w aplikacji Jarvo (panel HQ). Markdown się renderuje: nagłówki, pogrubienie, kursywa, ",
            "listy (też [ ] i [x]), tabele, cytaty, `kod`, bloki kodu i linki http(s)."
        );
        let wielowiersz = "Pierwsza linia: wartość\nDruga linia: wartość";
        let dane = json!({
            "platform_hints": {"api_server": {"replace": fragment}},
            "wielowiersz": wielowiersz,
            "koniec": "wartość:",
            "hash": "tekst # komentarz",
        });
        let tekst = dump(&dane);
        let linia = tekst.lines().find(|l| l.trim_start().starts_with("replace:")).unwrap();
        assert!(linia.trim_start().starts_with("replace: '"), "{linia}");
        assert!(
            tekst.contains("wielowiersz: \"Pierwsza linia: wartość\\nDruga linia: wartość\""),
            "{tekst}"
        );
        assert_eq!(wczytaj(&tekst).unwrap(), dane);

        let dlugi = format!("{}: {}\n{}: {}", "x".repeat(90), "pierwsza", "y".repeat(90), "druga");
        let dane = json!({"opis": dlugi});
        let tekst = dump(&dane);
        let linia = tekst.lines().find(|l| l.trim_start().starts_with("opis:")).unwrap();
        assert!(linia.contains("\\n") && linia.ends_with('"'), "{linia}");
        assert_eq!(wczytaj(&tekst).unwrap(), dane);
    }

    #[test]
    fn zapis_i_odczyt_profili_z_repo() {
        let profiles = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles");
        assert!(profiles.is_dir(), "brak katalogu profili: {}", profiles.display());
        let mut katalogi: Vec<_> = std::fs::read_dir(&profiles)
            .unwrap()
            .map(|wpis| wpis.unwrap().path())
            .filter(|p| p.is_dir())
            .collect();
        katalogi.sort();
        let mut sprawdzone = 0usize;
        for katalog in katalogi {
            let plik = katalog.join("config.yaml");
            if !plik.is_file() {
                continue;
            }
            let dane = wczytaj_plik(&plik)
                .unwrap_or_else(|e| panic!("{}: {e}", plik.display()))
                .unwrap_or_else(|| panic!("{}: pusty dokument", plik.display()));
            assert!(dane.is_object(), "{}: oczekiwano mapy", plik.display());
            let tekst = dump(&dane);
            let ponownie = wczytaj(&tekst).unwrap_or_else(|e| panic!("{}: {e}\n{tekst}", plik.display()));
            assert_eq!(ponownie, dane, "{}", plik.display());
            if plik.parent().unwrap().file_name().unwrap() == "jarvo" {
                let replace = dane
                    .pointer("/platform_hints/api_server/replace")
                    .and_then(Value::as_str)
                    .expect("profil jarvo: platform_hints.api_server.replace");
                assert!(replace.contains("Markdown się renderuje: nagłówki, pogrubienie, kursywa"));
                let linia = tekst.lines().find(|l| l.trim_start().starts_with("replace:")).unwrap();
                assert!(linia.trim_start().starts_with("replace: '"), "{linia}");
                assert!(!linia.trim_start().starts_with("replace: Rozmawiam"), "{linia}");
            }
            sprawdzone += 1;
        }
        assert!(sprawdzone >= 9, "sprawdzono {sprawdzone} plików profili");
    }
}
