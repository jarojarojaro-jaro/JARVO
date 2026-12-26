//! Dodatki lekkiej instalacji: `jarvo dodatki [nazwa…|--wszystkie]` (docs/INSTALER.md „Lekka instalacja”).
//!
//! Lekka instalacja (JARVO_LEKKA=1 przy instalacji) ma tylko rdzeń z sekcji `lekka` manifestu (vendor/natywne.yaml):
//! Hermesa z venvem, Pythona 3.13, uv, git, Node.js dla frontu panelu, ripgrep i jq. Dodatki z tej sekcji
//! (narzedzia, lektor, ocr, seo, dokumenty, media) doinstalowuje to polecenie bez ponownej instalacji: dopisuje je
//! do JARVO_DODATKI i uruchamia instalator aktywnej wersji z opcjami tej instalacji (jak `jarvo update`:
//! aktualizacja.opcje_instalacji), więc gotowe części zostają, nowe pobierają się z sumą z manifestu, a programy
//! floty, środowisko procesów i flota dostają nowe narzędzia; serwis startuje od nowa. Wybór zostaje w
//! `<stan>/ustawienia.json`, więc ponowna instalacja i `jarvo update` go trzymają. Samo `jarvo dodatki` pokazuje
//! profil, dodatki i miejsce, które zajmą (tylko odczyt). `jarvo status` i `jarvo doctor` biorą stąd wiersz o
//! profilu: brak dodatku to informacja, nie błąd.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::instalator::{
    SEKCJE_CZESCI, WSZYSTKIE_DODATKI, ZMIENNA_DODATKOW, ZMIENNA_LEKKA, blad_z_blad_i, gb, jest_lekka, lista_dodatkow,
    ustawienia,
};
use crate::manifest::{self, Wartosc};
use crate::srodowisko;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{float_json, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::sciezki::{self, Uklad};

/// Nazwa polecenia w komunikatach.
pub(crate) const POLECENIE: &str = "jarvo dodatki";

/// Błąd, po którym `stan` oddaje sam profil zamiast odmowy (nieczytelny manifest albo spis).
fn w_stanie_ignorowany(blad: &Blad) -> bool {
    match blad {
        Blad::System { .. } | Blad::Utf8 { .. } | Blad::Json { .. } => true,
        Blad::Komunikat { rodzaj, .. } => matches!(
            rodzaj,
            Rodzaj::System
                | Rodzaj::BrakPliku
                | Rodzaj::PlikIstnieje
                | Rodzaj::Zajety
                | Rodzaj::ZlaWartosc
                | Rodzaj::BrakKlucza
        ),
    }
}

/// To, co `jarvo dodatki` robi na systemie: miejsce, instalator, zmienne procesu i ekran.
pub trait Zaleznosci {
    /// `instalator.Profil(lekka=True, czesci=czesci)` i `instalator.potrzebne_miejsce(u, app, platforma,
    /// profil=profil, hermes_i_flota=False)`: pole `zostaje` każdej potrzeby.
    fn potrzebne_miejsce(
        &mut self,
        u: &Uklad,
        app: &Path,
        platforma: &str,
        czesci: &[(String, Vec<String>)],
    ) -> Result<Vec<i64>, Blad>;

    /// `instalator.katalog_aplikacji(u)`.
    fn katalog_aplikacji(&mut self, u: &Uklad) -> Result<PathBuf, Blad>;

    /// `instalator.braki_dodatkow(u, app, platforma)`.
    fn braki_dodatkow(&mut self, u: &Uklad, app: &Path, platforma: &str) -> Result<Vec<(String, Vec<String>)>, Blad>;

    /// Instalator aktywnej wersji.
    fn instaluj(&mut self, u: &Uklad, app: &Path, autostart: bool, start: bool, bez_path: bool) -> Result<i32, Blad>;

    /// `aktualizacja.opcje_instalacji(u, ot)`.
    fn opcje_instalacji(&mut self, u: &Uklad) -> Result<Vec<String>, Blad>;

    /// Zmienna procesu, którą czyta instalator.
    fn ustaw_env(&mut self, klucz: &str, wartosc: &str) -> Result<(), Blad>;

    /// Wiersz na stdout albo (`blad`) stderr.
    fn wypisz(&mut self, tekst: &str, blad: bool, flush: bool) -> Result<(), Blad>;
}

fn mapa<'a>(v: &'a Value, metoda: &str) -> Result<&'a Map<String, Value>, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute '{metoda}'", typ_pythona(inne)),
        )),
    }
}

/// `manifest.lekka(app).get("dodatki") or {}`.
fn sekcja_dodatkow(manifest_dane: &Value) -> Result<Value, Blad> {
    let mapa = mapa(manifest_dane, "get")?;
    Ok(mapa
        .get("dodatki")
        .filter(|v| prawdziwa(v))
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new())))
}

/// Elementy iterowalnej wartości jako napisy (`', '.join(x)`, `list(x)` dla słownika, listy i napisu).
fn elementy_tekstowe(v: &Value) -> Result<Vec<String>, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa.keys().cloned().collect()),
        Value::String(s) => Ok(s.chars().map(|z| z.to_string()).collect()),
        Value::Array(lista) => {
            let mut wynik = Vec::with_capacity(lista.len());
            for (i, el) in lista.iter().enumerate() {
                match el {
                    Value::String(s) => wynik.push(s.clone()),
                    inne => {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            format!("sequence item {i}: expected str, {} found", typ_pythona(inne)),
                        ));
                    }
                }
            }
            Ok(wynik)
        }
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

/// Klucz platformy albo `None`, gdy `sciezki.platforma` rzuciło `BladUkladu`.
fn platforma() -> Result<Option<String>, Blad> {
    match sciezki::platforma(None, None) {
        Ok(p) => Ok(Some(p)),
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::Uklad, ..
        }) => Ok(None),
        Err(blad) => Err(blad),
    }
}

/// Bajty, które zostaną na dysku po doinstalowaniu dodatków `nazwy` (części, których jeszcze nie ma; wspólne,
/// np. Python 3.12 i venv narzędzi, liczone raz): instalator.potrzebne_miejsce bez Hermesa i floty.
pub(crate) fn miejsce<I: Zaleznosci>(
    u: &Uklad,
    app: &Path,
    platforma: &str,
    nazwy: &[String],
    z: &mut I,
) -> Result<i64, Blad> {
    let manifest_dane = manifest::lekka(app)?;
    let sekcja = sekcja_dodatkow(&manifest_dane)?;
    let mut czesci = Vec::with_capacity(SEKCJE_CZESCI.len());
    for s in SEKCJE_CZESCI {
        let mut nazwy_czesci: Vec<String> = Vec::new();
        for d in nazwy {
            let wpis = sekcja.pobierz(d)?;
            let wpis = match wpis {
                Some(w) if prawdziwa(&w) => w,
                _ => Value::Object(Map::new()),
            };
            let czesc = wpis.pobierz(s)?;
            let czesc = match czesc {
                Some(w) if prawdziwa(&w) => w,
                _ => Value::Null,
            };
            if !matches!(czesc, Value::Null) {
                for n in elementy_tekstowe(&czesc)? {
                    if !nazwy_czesci.contains(&n) {
                        nazwy_czesci.push(n);
                    }
                }
            }
        }
        czesci.push((s.to_owned(), nazwy_czesci));
    }
    let zostaje = z.potrzebne_miejsce(u, app, platforma, &czesci)?;
    Ok(zostaje.into_iter().sum())
}

/// `{"profil": "lekka" | "pełna", "dodatki": {nazwa: {"opis", "jest", "brakuje", opcjonalnie "miejsce"}}}`:
/// dodatki sekcji `lekka` manifestu aktywnej wersji i ich wpisy w narzedzia.json. Tylko odczyt; bez manifestu
/// same profil.
pub fn stan<I: Zaleznosci>(
    u: &Uklad,
    app: Option<&Path>,
    platforma: Option<&str>,
    z_miejscem: bool,
    z: &mut I,
) -> Result<Value, Blad> {
    let app = match app {
        Some(p) => p.to_path_buf(),
        None => z.katalog_aplikacji(u)?,
    };
    let platforma = match platforma.filter(|s| !s.is_empty()) {
        Some(p) => Some(p.to_owned()),
        None => self::platforma()?,
    };
    let profil = if jest_lekka(u).map_err(blad_z_blad_i)? {
        "lekka"
    } else {
        "pełna"
    };
    let mut wynik = Map::new();
    wynik.insert("profil".to_owned(), Value::String(profil.to_owned()));
    wynik.insert("dodatki".to_owned(), Value::Object(Map::new()));
    let Some(platforma) = platforma else {
        return Ok(Value::Object(wynik));
    };
    let manifest_dane = match manifest::lekka(&app) {
        Ok(v) => v,
        Err(b) if w_stanie_ignorowany(&b) => return Ok(Value::Object(wynik)),
        Err(b) => return Err(b),
    };
    let sekcja = match sekcja_dodatkow(&manifest_dane) {
        Ok(v) => v,
        Err(b) if w_stanie_ignorowany(&b) => return Ok(Value::Object(wynik)),
        Err(b) => return Err(b),
    };
    let braki = match z.braki_dodatkow(u, &app, &platforma) {
        Ok(v) => v,
        Err(e) if w_stanie_ignorowany(&e) => return Ok(Value::Object(wynik)),
        Err(e) => return Err(e),
    };
    let mapa_sekcji = mapa(&sekcja, "items")?;
    let mut dodatki = Map::new();
    for (nazwa, wpis) in mapa_sekcji {
        let brak = braki
            .iter()
            .find(|(k, _)| k == nazwa)
            .map_or_else(Vec::new, |(_, v)| v.clone());
        let wpis_wartosc = if prawdziwa(wpis) {
            wpis.clone()
        } else {
            Value::Object(Map::new())
        };
        let opis_raw = wpis_wartosc.pobierz("opis")?;
        let opis_val = match opis_raw {
            Some(v) if prawdziwa(&v) => v,
            _ => Value::String(String::new()),
        };
        let opis = tekst_pythona(&opis_val);
        let mut d = Map::new();
        d.insert("opis".to_owned(), Value::String(opis));
        d.insert("jest".to_owned(), Value::Bool(brak.is_empty()));
        d.insert(
            "brakuje".to_owned(),
            Value::Array(brak.iter().map(|s| Value::String(s.clone())).collect()),
        );
        if z_miejscem && !brak.is_empty() {
            let m = miejsce(u, &app, &platforma, std::slice::from_ref(nazwa), z)?;
            d.insert("miejsce".to_owned(), Value::Number(m.into()));
        }
        dodatki.insert(nazwa.clone(), Value::Object(d));
    }
    wynik.insert("dodatki".to_owned(), Value::Object(dodatki));
    Ok(Value::Object(wynik))
}

/// Wiersz profilu do `jarvo status` i `jarvo doctor`.
pub fn opis(st: &Value) -> Result<String, Blad> {
    let profil = st.pobierz("profil")?;
    if profil.as_ref().and_then(Value::as_str) != Some("lekka") {
        return Ok("pełna (wszystkie części instalacji)".to_owned());
    }
    let dodatki = st.element("dodatki")?;
    let mapa_dodatkow = mapa(&dodatki, "items")?;
    let mut jest = Vec::new();
    let mut brak = Vec::new();
    for (nazwa, d) in mapa_dodatkow {
        let flaga = d.element("jest")?;
        if prawdziwa(&flaga) {
            jest.push(nazwa.as_str());
        } else {
            brak.push(nazwa.as_str());
        }
    }
    let mut tekst = format!(
        "lekka, dodatki: {}",
        if jest.is_empty() {
            "brak".to_owned()
        } else {
            jest.join(", ")
        }
    );
    if !brak.is_empty() {
        tekst.push_str(&format!(
            "; nie zainstalowane: {} ({POLECENIE} <nazwa>)",
            brak.join(", ")
        ));
    }
    Ok(tekst)
}

/// Wynik `jarvo doctor`: profil i dodatki, których nie ma, zawsze jako informacja („ok”).
pub fn sprawdzenie<I: Zaleznosci>(u: &Uklad, z: &mut I) -> Result<Value, Blad> {
    let st = stan(u, None, None, false, z)?;
    let opis_tekst = opis(&st)?;
    let mut wynik = Map::new();
    wynik.insert("nazwa".to_owned(), Value::String("profil instalacji".to_owned()));
    wynik.insert("stan".to_owned(), Value::String("ok".to_owned()));
    wynik.insert("opis".to_owned(), Value::String(opis_tekst));
    wynik.insert("rada".to_owned(), Value::String(String::new()));
    Ok(Value::Object(wynik))
}

/// Lista dodatków dla `jarvo dodatki` bez nazw (tylko odczyt).
pub(crate) fn wypisz_liste<I: Zaleznosci>(st: &Value, z: &mut I) -> Result<(), Blad> {
    let profil = st.element("profil")?;
    let lekka = profil.as_str() == Some("lekka");
    let naglowek = if lekka {
        "Profil instalacji: lekka (JARVO_LEKKA=1 w <stan>/ustawienia.json)"
    } else {
        "Profil instalacji: pełna (dodatki są częścią instalacji)"
    };
    z.wypisz(naglowek, false, false)?;
    let dodatki = st.element("dodatki")?;
    if !prawdziwa(&dodatki) {
        z.wypisz("Ta wersja Jarva nie ma dodatków lekkiej instalacji.", false, false)?;
        return Ok(());
    }
    let mapa_dodatkow = mapa(&dodatki, "items")?;
    let szer = mapa_dodatkow.keys().map(|n| n.chars().count()).max().unwrap_or(0);
    let mut jakis_brak = false;
    for (nazwa, d) in mapa_dodatkow {
        let rozmiar = match d.pobierz("miejsce")? {
            Some(v) if prawdziwa(&v) => {
                let gb = gb(float_json(&v)?);
                format!(" (ok. {gb} GB na dysku)")
            }
            _ => String::new(),
        };
        let jest = prawdziwa(&d.element("jest")?);
        if !jest {
            jakis_brak = true;
        }
        let opis_wartosc = d.element("opis")?;
        let opis_tekst = tekst_pythona(&opis_wartosc);
        let status = if jest { "jest" } else { "brak" };
        z.wypisz(
            &format!("  [{status}]  {nazwa:<szer$}  {opis_tekst}{rozmiar}"),
            false,
            false,
        )?;
    }
    if lekka && jakis_brak {
        z.wypisz(
            &format!("Doinstalowanie: {POLECENIE} <nazwa> [<nazwa>…] albo {POLECENIE} --wszystkie."),
            false,
            false,
        )?;
    }
    Ok(())
}

/// `jarvo dodatki`: bez nazw lista (tylko odczyt), z nazwami albo --wszystkie instalacja (instalator aktywnej
/// wersji z JARVO_DODATKI uzupełnionym o nowe dodatki). Kod 2 = nieznana nazwa.
pub fn polecenie<I: Zaleznosci>(u: &Uklad, nazwy_arg: &[String], wszystkie: bool, z: &mut I) -> Result<i32, Blad> {
    let biez = srodowisko::biezace(u);
    let app_biez = biez.pobierz("app")?;
    if !app_biez.as_ref().is_some_and(prawdziwa) {
        z.wypisz(
            &format!(
                "Jarvo nie jest zainstalowane w {}. Lekka instalacja: JARVO_LEKKA=1 przed `bash` w poleceniu \
                 instalacji (docs/INSTALER.md).",
                u.root.to_string_lossy()
            ),
            true,
            false,
        )?;
        return Ok(1);
    }
    let app = z.katalog_aplikacji(u)?;
    let platforma = platforma()?;
    let manifest_dane = manifest::lekka(&app)?;
    let sekcja = sekcja_dodatkow(&manifest_dane)?;
    let tekst_nazw = nazwy_arg.join(" ");
    let nazwy = lista_dodatkow(&tekst_nazw);
    if nazwy.is_empty() && !wszystkie {
        let st = stan(u, Some(&app), platforma.as_deref(), true, z)?;
        wypisz_liste(&st, z)?;
        return Ok(0);
    }
    let mut nieznane = Vec::new();
    for n in &nazwy {
        if !sekcja.zawiera(n.as_str())? {
            nieznane.push(n.clone());
        }
    }
    if !nieznane.is_empty() {
        let sa = elementy_tekstowe(&sekcja)?.join(", ");
        let sa = if sa.is_empty() { "żadne".to_owned() } else { sa };
        z.wypisz(
            &format!(
                "Nie znam dodatku: {}. Są: {sa} (albo --wszystkie).",
                nieznane.join(", ")
            ),
            true,
            false,
        )?;
        return Ok(2);
    }
    if !jest_lekka(u).map_err(blad_z_blad_i)? {
        z.wypisz(
            "To pełna instalacja: dodatki już w niej są (brakujące części naprawi `jarvo instaluj`).",
            false,
            false,
        )?;
        return Ok(0);
    }
    let Some(platforma) = platforma else {
        z.wypisz(
            "Nie znam platformy tego komputera: dodatków nie doinstaluję.",
            true,
            false,
        )?;
        return Ok(1);
    };
    let st = stan(u, Some(&app), Some(&platforma), false, z)?;
    let chciane: Vec<String> = if wszystkie { elementy_tekstowe(&sekcja)? } else { nazwy };
    let nowe: Vec<String> = {
        let dodatki = st.element("dodatki")?;
        let mapa_dodatkow = mapa(&dodatki, "get")?;
        let mut nowe = Vec::new();
        for n in &chciane {
            let jest = match mapa_dodatkow.get(n) {
                Some(d) => d.pobierz("jest")?,
                None => None,
            };
            if !jest.as_ref().is_some_and(prawdziwa) {
                nowe.push(n.clone());
            }
        }
        nowe
    };
    if nowe.is_empty() {
        z.wypisz(&format!("Już są: {}.", chciane.join(", ")), false, false)?;
        return Ok(0);
    }
    let ustawienia = ustawienia(u).map_err(blad_z_blad_i)?;
    let zapisana_wartosc = ustawienia
        .iter()
        .find(|(k, _)| k == ZMIENNA_DODATKOW)
        .map_or_else(String::new, |(_, v)| v.clone());
    let zapisane = lista_dodatkow(&zapisana_wartosc);
    let wartosc = if wszystkie || zapisane.iter().any(|n| n == WSZYSTKIE_DODATKI) {
        WSZYSTKIE_DODATKI.to_owned()
    } else {
        let mut polaczone: Vec<String> = Vec::new();
        for n in zapisane.iter().chain(nowe.iter()) {
            if !polaczone.contains(n) {
                polaczone.push(n.clone());
            }
        }
        polaczone.join(",")
    };
    z.ustaw_env(ZMIENNA_LEKKA, "1")?;
    z.ustaw_env(ZMIENNA_DODATKOW, &wartosc)?;
    let gb = gb(miejsce(u, &app, &platforma, &nowe, z)? as f64);
    z.wypisz(
        &format!(
            "Doinstalowuję: {} (ok. {gb} GB na dysku). Instalator zostawia gotowe części i uruchamia serwis od nowa.",
            nowe.join(", ")
        ),
        false,
        true,
    )?;
    let opcje = z.opcje_instalacji(u)?;
    let kod = z.instaluj(
        u,
        &app,
        !opcje.iter().any(|o| o == "--bez-autostartu"),
        !opcje.iter().any(|o| o == "--bez-startu"),
        opcje.iter().any(|o| o == "--bez-path"),
    )?;
    Ok(kod)
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;
    use serde_json::json;

    type WywolanieMiejsca = (PathBuf, String, Vec<(String, Vec<String>)>);

    struct Atrapa {
        zostaje: Vec<i64>,
        braki: Vec<(String, Vec<String>)>,
        blad_braki: Option<Blad>,
        wypisane: Vec<(String, bool, bool)>,
        potrzebne_wywolania: Vec<WywolanieMiejsca>,
    }

    impl Atrapa {
        fn nowa() -> Self {
            Atrapa {
                zostaje: Vec::new(),
                braki: Vec::new(),
                blad_braki: None,
                wypisane: Vec::new(),
                potrzebne_wywolania: Vec::new(),
            }
        }
    }

    impl Zaleznosci for Atrapa {
        fn potrzebne_miejsce(
            &mut self,
            _u: &Uklad,
            app: &Path,
            platforma: &str,
            czesci: &[(String, Vec<String>)],
        ) -> Result<Vec<i64>, Blad> {
            self.potrzebne_wywolania
                .push((app.to_path_buf(), platforma.to_owned(), czesci.to_vec()));
            Ok(self.zostaje.clone())
        }

        fn katalog_aplikacji(&mut self, _u: &Uklad) -> Result<PathBuf, Blad> {
            Ok(PathBuf::new())
        }

        fn braki_dodatkow(
            &mut self,
            _u: &Uklad,
            _app: &Path,
            _platforma: &str,
        ) -> Result<Vec<(String, Vec<String>)>, Blad> {
            if let Some(blad) = self.blad_braki.take() {
                return Err(blad);
            }
            Ok(self.braki.clone())
        }

        fn instaluj(
            &mut self,
            _u: &Uklad,
            _app: &Path,
            _autostart: bool,
            _start: bool,
            _bez_path: bool,
        ) -> Result<i32, Blad> {
            Ok(0)
        }

        fn opcje_instalacji(&mut self, _u: &Uklad) -> Result<Vec<String>, Blad> {
            Ok(Vec::new())
        }

        fn ustaw_env(&mut self, _klucz: &str, _wartosc: &str) -> Result<(), Blad> {
            Ok(())
        }

        fn wypisz(&mut self, tekst: &str, blad: bool, flush: bool) -> Result<(), Blad> {
            self.wypisane.push((tekst.to_owned(), blad, flush));
            Ok(())
        }
    }

    fn uklad_testowy(k: &Katalog) -> Uklad {
        let root = k.sciezka().join("j");
        let program = root.join("program");
        Uklad {
            root: root.clone(),
            program,
            dane: root.join("dane"),
            stan: root.join("stan"),
            logi: root.join("logi"),
            cache: root.join("cache"),
            build: root.join("build"),
        }
    }

    fn ustaw_lekka(u: &Uklad) {
        std::fs::create_dir_all(&u.stan).unwrap();
        std::fs::write(u.stan.join("ustawienia.json"), r#"{"JARVO_LEKKA": "1"}"#).unwrap();
    }

    fn sekcja_dodatkow_testowa() -> Value {
        json!({
            "rdzen": {"narzedzia": ["uv", "python313"]},
            "dodatki": {
                "dokumenty": {"opis": "pandoc", "narzedzia": ["pandoc"]},
                "narzedzia": {"opis": "venv narzędzi", "narzedzia": ["python312"], "venvy": ["narzedzia"]}
            }
        })
    }

    fn app_z_manifestem(k: &Katalog, sekcja: Value) -> PathBuf {
        let app = k.sciezka().join("app-dodatki");
        std::fs::create_dir_all(app.join("vendor")).unwrap();
        std::fs::create_dir_all(app.join("jarvo")).unwrap();
        std::fs::write(app.join("jarvo").join("start.py"), "# atrapa\n").unwrap();
        let manifest = json!({"version": 1, "lekka": sekcja});
        std::fs::write(app.join("vendor").join("natywne.lock.json"), manifest.to_string()).unwrap();
        app
    }

    #[test]
    fn miejsce_sklada_czesci_z_sekcji_manifestu() {
        let k = Katalog::nowy();
        let app = app_z_manifestem(&k, sekcja_dodatkow_testowa());
        let u = uklad_testowy(&k);
        let mut z = Atrapa::nowa();
        z.zostaje = vec![100, 200];
        let wynik = miejsce(
            &u,
            &app,
            "linux-x64",
            &["dokumenty".to_owned(), "narzedzia".to_owned(), "nieznany".to_owned()],
            &mut z,
        )
        .unwrap();
        assert_eq!(wynik, 300);
        assert_eq!(z.potrzebne_wywolania.len(), 1);
        let (app_w, platforma_w, czesci) = &z.potrzebne_wywolania[0];
        assert_eq!(app_w, &app);
        assert_eq!(platforma_w, "linux-x64");
        let mapa: std::collections::BTreeMap<_, _> = czesci.iter().cloned().collect();
        assert_eq!(
            mapa.get("narzedzia").unwrap(),
            &vec!["pandoc".to_owned(), "python312".to_owned()]
        );
        assert_eq!(mapa.get("venvy").unwrap(), &vec!["narzedzia".to_owned()]);
        assert!(mapa.get("modele").unwrap().is_empty());
        assert!(mapa.get("kroki").unwrap().is_empty());
        assert!(mapa.get("zrodla_skilli").unwrap().is_empty());
    }

    #[test]
    fn stan_lista_dodatkow_i_braki() {
        let k = Katalog::nowy();
        let app = app_z_manifestem(&k, sekcja_dodatkow_testowa());
        let u = uklad_testowy(&k);
        let mut z = Atrapa::nowa();
        ustaw_lekka(&u);
        z.braki = vec![
            ("dokumenty".to_owned(), Vec::new()),
            ("narzedzia".to_owned(), vec!["python312".to_owned()]),
        ];
        let st = stan(&u, Some(&app), Some("linux-x64"), false, &mut z).unwrap();
        assert_eq!(st["profil"].as_str(), Some("lekka"));
        assert_eq!(st["dodatki"]["dokumenty"]["jest"].as_bool(), Some(true));
        assert_eq!(st["dodatki"]["dokumenty"]["brakuje"], json!([]));
        assert_eq!(st["dodatki"]["narzedzia"]["jest"].as_bool(), Some(false));
        assert_eq!(st["dodatki"]["narzedzia"]["brakuje"], json!(["python312"]));
        assert_eq!(st["dodatki"]["narzedzia"]["opis"].as_str(), Some("venv narzędzi"));
    }

    #[test]
    fn stan_pelna_instalacja_i_miejsce() {
        let k = Katalog::nowy();
        let app = app_z_manifestem(&k, sekcja_dodatkow_testowa());
        let u = uklad_testowy(&k);
        let mut z = Atrapa::nowa();
        z.braki = vec![("dokumenty".to_owned(), vec!["pandoc".to_owned()])];
        z.zostaje = vec![30 * 1024 * 1024];
        let st = stan(&u, Some(&app), Some("linux-x64"), false, &mut z).unwrap();
        assert_eq!(st["profil"].as_str(), Some("pełna"));
        assert_eq!(st["dodatki"]["dokumenty"]["brakuje"], json!(["pandoc"]));
        assert!(st["dodatki"]["dokumenty"].get("miejsce").is_none());
        let st = stan(&u, Some(&app), Some("linux-x64"), true, &mut z).unwrap();
        assert_eq!(st["dodatki"]["dokumenty"]["miejsce"].as_i64(), Some(30 * 1024 * 1024));
    }

    #[test]
    fn stan_bez_manifestu_zwraca_sam_profil() {
        let k = Katalog::nowy();
        let u = uklad_testowy(&k);
        let mut z = Atrapa::nowa();
        ustaw_lekka(&u);
        let app = k.sciezka().join("brak");
        let st = stan(&u, Some(&app), Some("linux-x64"), false, &mut z).unwrap();
        assert_eq!(st["profil"].as_str(), Some("lekka"));
        assert_eq!(st["dodatki"], json!({}));
    }

    #[test]
    fn stan_polyka_blad_wartosci_a_inne_przepuszcza() {
        let k = Katalog::nowy();
        let app = app_z_manifestem(&k, sekcja_dodatkow_testowa());
        let u = uklad_testowy(&k);
        let mut z = Atrapa::nowa();
        ustaw_lekka(&u);
        z.blad_braki = Some(Blad::komunikat(Rodzaj::ZlaWartosc, "zła wartość"));
        let st = stan(&u, Some(&app), Some("linux-x64"), false, &mut z).unwrap();
        assert_eq!(st["dodatki"], json!({}));
        z.blad_braki = Some(Blad::komunikat(Rodzaj::ZlyTyp, "zły typ"));
        let blad = stan(&u, Some(&app), Some("linux-x64"), false, &mut z).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                ..
            }
        ));
    }

    #[test]
    fn wypisz_liste_bez_dodatkow_i_pelna() {
        let mut z = Atrapa::nowa();
        wypisz_liste(&json!({"profil": "pełna", "dodatki": {}}), &mut z).unwrap();
        let linie: Vec<&str> = z.wypisane.iter().map(|(t, _, _)| t.as_str()).collect();
        assert_eq!(
            linie,
            vec![
                "Profil instalacji: pełna (dodatki są częścią instalacji)",
                "Ta wersja Jarva nie ma dodatków lekkiej instalacji.",
            ]
        );
    }
}
