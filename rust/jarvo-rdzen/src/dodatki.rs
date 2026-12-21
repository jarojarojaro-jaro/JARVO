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
//!
//! `jarvo/instalator.py` i `jarvo/aktualizacja.py` nie są jeszcze w Ruście, więc wołamy je przez interfejs zwrotny
//! `Zaleznosci` (wiążanie PyO3 woła prawdziwe moduły Pythona, testy rdzenia mają własną implementację).

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::manifest::{self, Wartosc};
use crate::sciezki::{self, Uklad};
use crate::srodowisko;

/// Nazwa polecenia w komunikatach.
pub const POLECENIE: &str = "jarvo dodatki";

/// Nazwa polecenia w parserze argparse.
pub const NAZWA_POLECENIA: &str = "dodatki";
/// Pomoc polecenia `jarvo dodatki`.
pub const POMOC_POLECENIA: &str = "dodatki lekkiej instalacji: lista albo doinstalowanie (ocr, lektor, media…)";
/// Opis polecenia `jarvo dodatki`.
pub const OPIS_POLECENIA: &str = "Bez nazw: profil instalacji i dodatki z miejscem na dysku. Z nazwami albo \
                                  --wszystkie: doinstalowanie bez ponownej instalacji (instalator aktywnej wersji \
                                  z opcjami tej instalacji; wybór zostaje na `jarvo update`).";
/// Pomoc argumentu `nazwy`.
pub const POMOC_NAZW: &str = "dodatki do doinstalowania (lista: jarvo dodatki)";
/// Pomoc argumentu `--wszystkie`.
pub const POMOC_WSZYSTKIE: &str = "wszystkie dodatki (także te, które dojdą w nowych wersjach)";

/// Czy błąd jest połykany przez `stan` (`except (OSError, ValueError, KeyError)` w Pythonie).
pub trait BladZaleznosci {
    /// Czy `stan` ma wrócić z częściowym wynikiem zamiast błędu.
    fn w_stanie_ignorowany(&self) -> bool;
}

impl BladZaleznosci for Blad {
    fn w_stanie_ignorowany(&self) -> bool {
        match self {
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
}

/// Interfejs zwrotny do modułów jeszcze nie przeniesionych do Rusta (`jarvo/instalator.py`,
/// `jarvo/aktualizacja.py`) i wyjścia polecenia. Wiązanie PyO3 woła prawdziwe moduły Pythona (z monkeypatchami
/// testów), testy rdzenia mają własną implementację.
pub trait Zaleznosci {
    type Blad: From<Blad> + BladZaleznosci;

    /// `instalator.SEKCJE_CZESCI`.
    fn sekcje_czesci(&mut self) -> Result<Vec<String>, Self::Blad>;

    /// `instalator.Profil(lekka=True, czesci=czesci)` i `instalator.potrzebne_miejsce(u, app, platforma,
    /// profil=profil, hermes_i_flota=False)`: pole `zostaje` każdej potrzeby.
    fn potrzebne_miejsce(
        &mut self,
        u: &Uklad,
        app: &Path,
        platforma: &str,
        czesci: &[(String, Vec<String>)],
    ) -> Result<Vec<i64>, Self::Blad>;

    /// `instalator.katalog_aplikacji(u)`.
    fn katalog_aplikacji(&mut self, u: &Uklad) -> Result<PathBuf, Self::Blad>;

    /// `instalator.jest_lekka(u)`.
    fn jest_lekka(&mut self, u: &Uklad) -> Result<bool, Self::Blad>;

    /// `instalator.braki_dodatkow(u, app, platforma)`.
    fn braki_dodatkow(
        &mut self,
        u: &Uklad,
        app: &Path,
        platforma: &str,
    ) -> Result<Vec<(String, Vec<String>)>, Self::Blad>;

    /// `instalator.gb(bajty)`.
    fn gb(&mut self, bajty: f64) -> Result<String, Self::Blad>;

    /// `instalator.lista_dodatkow(tekst)`.
    fn lista_dodatkow(&mut self, tekst: &str) -> Result<Vec<String>, Self::Blad>;

    /// `instalator.ustawienia(u)`.
    fn ustawienia(&mut self, u: &Uklad) -> Result<Vec<(String, String)>, Self::Blad>;

    /// `instalator.ZMIENNA_LEKKA`.
    fn zmienna_lekka(&mut self) -> Result<String, Self::Blad>;

    /// `instalator.ZMIENNA_DODATKOW`.
    fn zmienna_dodatkow(&mut self) -> Result<String, Self::Blad>;

    /// `instalator.WSZYSTKIE_DODATKI`.
    fn wszystkie_dodatki(&mut self) -> Result<String, Self::Blad>;

    /// `instalator.instaluj(u, app, autostart=…, start=…, bez_path=…, otoczenie=ot)`.
    fn instaluj(
        &mut self,
        u: &Uklad,
        app: &Path,
        autostart: bool,
        start: bool,
        bez_path: bool,
    ) -> Result<i32, Self::Blad>;

    /// `ot.modul("aktualizacja").opcje_instalacji(u, ot)`.
    fn opcje_instalacji(&mut self, u: &Uklad) -> Result<Vec<String>, Self::Blad>;

    /// `ot.env[klucz] = wartosc`.
    fn ustaw_env(&mut self, klucz: &str, wartosc: &str) -> Result<(), Self::Blad>;

    /// `print(tekst[, file=sys.stderr][, flush=True])`.
    fn wypisz(&mut self, tekst: &str, blad: bool, flush: bool) -> Result<(), Self::Blad>;
}

/// Budowanie parsera argparse polecenia `jarvo dodatki` (w wiązaniu PyO3 prawdziwy argparse).
pub trait BudowniczyPolecenia {
    type Blad;

    /// `sub.add_parser(nazwa, help=help, description=opis)`.
    fn dodaj_parser(&mut self, nazwa: &str, help: &str, opis: &str) -> Result<(), Self::Blad>;
    /// `parser.add_argument(nazwa, nargs=nargs, metavar=metavar, help=help)`.
    fn dodaj_nazwy(&mut self, nazwa: &str, nargs: &str, metavar: &str, help: &str) -> Result<(), Self::Blad>;
    /// `parser.add_argument(nazwa, action=action, help=help)`.
    fn dodaj_wszystkie(&mut self, nazwa: &str, action: &str, help: &str) -> Result<(), Self::Blad>;
    /// `parser.set_defaults(funkcja=polecenie)`.
    fn ustaw_funkcje(&mut self) -> Result<(), Self::Blad>;
}

fn w_blad<I: Zaleznosci>(blad: Blad) -> I::Blad {
    let wynik: I::Blad = blad.into();
    wynik
}

fn mapa<'a>(v: &'a Value, metoda: &str) -> Result<&'a Map<String, Value>, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute '{metoda}'", manifest::typ_pythona(inne)),
        )),
    }
}

/// `manifest.lekka(app).get("dodatki") or {}`.
fn sekcja_dodatkow(manifest_dane: &Value) -> Result<Value, Blad> {
    let mapa = mapa(manifest_dane, "get")?;
    Ok(mapa
        .get("dodatki")
        .filter(|v| manifest::prawdziwa(*v))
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
                            format!("sequence item {i}: expected str, {} found", manifest::typ_pythona(inne)),
                        ));
                    }
                }
            }
            Ok(wynik)
        }
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", manifest::typ_pythona(inne)),
        )),
    }
}

/// Wartość `d['miejsce']` jako liczba bajtów do `instalator.gb`.
fn liczba_bajtow(v: &Value) -> Result<f64, Blad> {
    match v {
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "liczba poza zakresem")),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "unsupported operand type(s) for /: '{}' and 'float'",
                manifest::typ_pythona(inne)
            ),
        )),
    }
}

/// `_platforma`: klucz platformy albo `None`, gdy `sciezki.platforma` rzuciło `BladUkladu`.
pub fn platforma() -> Result<Option<String>, Blad> {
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
pub fn miejsce<I: Zaleznosci>(
    u: &Uklad,
    app: &Path,
    platforma: &str,
    nazwy: &[String],
    z: &mut I,
) -> Result<i64, I::Blad> {
    let manifest_dane = manifest::lekka(app).map_err(w_blad::<I>)?;
    let sekcja = sekcja_dodatkow(&manifest_dane).map_err(w_blad::<I>)?;
    let sekcje = z.sekcje_czesci()?;
    let mut czesci = Vec::with_capacity(sekcje.len());
    for s in sekcje {
        let mut nazwy_czesci: Vec<String> = Vec::new();
        for d in nazwy {
            let wpis = sekcja.pobierz(d).map_err(w_blad::<I>)?;
            let wpis = match wpis {
                Some(w) if manifest::prawdziwa(&w) => w,
                _ => Value::Object(Map::new()),
            };
            let czesc = wpis.pobierz(&s).map_err(w_blad::<I>)?;
            let czesc = match czesc {
                Some(w) if manifest::prawdziwa(&w) => w,
                _ => Value::Null,
            };
            if !matches!(czesc, Value::Null) {
                for n in elementy_tekstowe(&czesc).map_err(w_blad::<I>)? {
                    if !nazwy_czesci.contains(&n) {
                        nazwy_czesci.push(n);
                    }
                }
            }
        }
        czesci.push((s, nazwy_czesci));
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
) -> Result<Value, I::Blad> {
    let app = match app {
        Some(p) => p.to_path_buf(),
        None => z.katalog_aplikacji(u)?,
    };
    let platforma = match platforma.filter(|s| !s.is_empty()) {
        Some(p) => Some(p.to_owned()),
        None => self::platforma().map_err(w_blad::<I>)?,
    };
    let profil = if z.jest_lekka(u)? { "lekka" } else { "pełna" };
    let mut wynik = Map::new();
    wynik.insert("profil".to_owned(), Value::String(profil.to_owned()));
    wynik.insert("dodatki".to_owned(), Value::Object(Map::new()));
    let Some(platforma) = platforma else {
        return Ok(Value::Object(wynik));
    };
    let manifest_dane = match manifest::lekka(&app) {
        Ok(v) => v,
        Err(b) if b.w_stanie_ignorowany() => return Ok(Value::Object(wynik)),
        Err(b) => return Err(w_blad::<I>(b)),
    };
    let sekcja = match sekcja_dodatkow(&manifest_dane) {
        Ok(v) => v,
        Err(b) if b.w_stanie_ignorowany() => return Ok(Value::Object(wynik)),
        Err(b) => return Err(w_blad::<I>(b)),
    };
    let braki = match z.braki_dodatkow(u, &app, &platforma) {
        Ok(v) => v,
        Err(e) if e.w_stanie_ignorowany() => return Ok(Value::Object(wynik)),
        Err(e) => return Err(e),
    };
    let mapa_sekcji = mapa(&sekcja, "items").map_err(w_blad::<I>)?;
    let mut dodatki = Map::new();
    for (nazwa, wpis) in mapa_sekcji {
        let brak = braki
            .iter()
            .find(|(k, _)| k == nazwa)
            .map_or_else(Vec::new, |(_, v)| v.clone());
        let wpis_wartosc = if manifest::prawdziwa(wpis) {
            wpis.clone()
        } else {
            Value::Object(Map::new())
        };
        let opis_raw = wpis_wartosc.pobierz("opis").map_err(w_blad::<I>)?;
        let opis_val = match opis_raw {
            Some(v) if manifest::prawdziwa(&v) => v,
            _ => Value::String(String::new()),
        };
        let opis = manifest::tekst_pythona(&opis_val);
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
        if manifest::prawdziwa(&flaga) {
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
pub fn sprawdzenie<I: Zaleznosci>(u: &Uklad, z: &mut I) -> Result<Value, I::Blad> {
    let st = stan(u, None, None, false, z)?;
    let opis_tekst = opis(&st).map_err(w_blad::<I>)?;
    let mut wynik = Map::new();
    wynik.insert("nazwa".to_owned(), Value::String("profil instalacji".to_owned()));
    wynik.insert("stan".to_owned(), Value::String("ok".to_owned()));
    wynik.insert("opis".to_owned(), Value::String(opis_tekst));
    wynik.insert("rada".to_owned(), Value::String(String::new()));
    Ok(Value::Object(wynik))
}

/// Lista dodatków dla `jarvo dodatki` bez nazw (tylko odczyt).
pub fn wypisz_liste<I: Zaleznosci>(st: &Value, z: &mut I) -> Result<(), I::Blad> {
    let profil = st.element("profil").map_err(w_blad::<I>)?;
    let lekka = profil.as_str() == Some("lekka");
    let naglowek = if lekka {
        "Profil instalacji: lekka (JARVO_LEKKA=1 w <stan>/ustawienia.json)"
    } else {
        "Profil instalacji: pełna (dodatki są częścią instalacji)"
    };
    z.wypisz(naglowek, false, false)?;
    let dodatki = st.element("dodatki").map_err(w_blad::<I>)?;
    if !manifest::prawdziwa(&dodatki) {
        z.wypisz("Ta wersja Jarva nie ma dodatków lekkiej instalacji.", false, false)?;
        return Ok(());
    }
    let mapa_dodatkow = mapa(&dodatki, "items").map_err(w_blad::<I>)?;
    let szer = mapa_dodatkow.keys().map(|n| n.chars().count()).max().unwrap_or(0);
    let mut jakis_brak = false;
    for (nazwa, d) in mapa_dodatkow {
        let rozmiar = match d.pobierz("miejsce").map_err(w_blad::<I>)? {
            Some(v) if manifest::prawdziwa(&v) => {
                let bajty = liczba_bajtow(&v).map_err(w_blad::<I>)?;
                let gb = z.gb(bajty)?;
                format!(" (ok. {gb} GB na dysku)")
            }
            _ => String::new(),
        };
        let jest = manifest::prawdziwa(&d.element("jest").map_err(w_blad::<I>)?);
        if !jest {
            jakis_brak = true;
        }
        let opis_wartosc = d.element("opis").map_err(w_blad::<I>)?;
        let opis_tekst = manifest::tekst_pythona(&opis_wartosc);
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
pub fn polecenie<I: Zaleznosci>(u: &Uklad, nazwy_arg: &[String], wszystkie: bool, z: &mut I) -> Result<i32, I::Blad> {
    let biez = srodowisko::biezace(u);
    let app_biez = biez.pobierz("app").map_err(w_blad::<I>)?;
    if !app_biez.as_ref().is_some_and(manifest::prawdziwa) {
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
    let platforma = platforma().map_err(w_blad::<I>)?;
    let manifest_dane = manifest::lekka(&app).map_err(w_blad::<I>)?;
    let sekcja = sekcja_dodatkow(&manifest_dane).map_err(w_blad::<I>)?;
    let tekst_nazw = nazwy_arg.join(" ");
    let nazwy = z.lista_dodatkow(&tekst_nazw)?;
    if nazwy.is_empty() && !wszystkie {
        let st = stan(u, Some(&app), platforma.as_deref(), true, z)?;
        wypisz_liste(&st, z)?;
        return Ok(0);
    }
    let mut nieznane = Vec::new();
    for n in &nazwy {
        if !sekcja.zawiera(n.as_str()).map_err(w_blad::<I>)? {
            nieznane.push(n.clone());
        }
    }
    if !nieznane.is_empty() {
        let sa = elementy_tekstowe(&sekcja).map_err(w_blad::<I>)?.join(", ");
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
    if !z.jest_lekka(u)? {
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
    let chciane: Vec<String> = if wszystkie {
        elementy_tekstowe(&sekcja).map_err(w_blad::<I>)?
    } else {
        nazwy
    };
    let nowe: Vec<String> = {
        let dodatki = st.element("dodatki").map_err(w_blad::<I>)?;
        let mapa_dodatkow = mapa(&dodatki, "get").map_err(w_blad::<I>)?;
        let mut nowe = Vec::new();
        for n in &chciane {
            let jest = match mapa_dodatkow.get(n) {
                Some(d) => d.pobierz("jest").map_err(w_blad::<I>)?,
                None => None,
            };
            if !jest.as_ref().is_some_and(manifest::prawdziwa) {
                nowe.push(n.clone());
            }
        }
        nowe
    };
    if nowe.is_empty() {
        z.wypisz(&format!("Już są: {}.", chciane.join(", ")), false, false)?;
        return Ok(0);
    }
    let ustawienia = z.ustawienia(u)?;
    let zmienna_dodatkow = z.zmienna_dodatkow()?;
    let zapisana_wartosc = ustawienia
        .iter()
        .find(|(k, _)| k == &zmienna_dodatkow)
        .map_or_else(String::new, |(_, v)| v.clone());
    let zapisane = z.lista_dodatkow(&zapisana_wartosc)?;
    let wartosc = if wszystkie {
        z.wszystkie_dodatki()?
    } else {
        let wszystkie_dodatki = z.wszystkie_dodatki()?;
        if zapisane.contains(&wszystkie_dodatki) {
            wszystkie_dodatki
        } else {
            let mut polaczone: Vec<String> = Vec::new();
            for n in zapisane.iter().chain(nowe.iter()) {
                if !polaczone.contains(n) {
                    polaczone.push(n.clone());
                }
            }
            polaczone.join(",")
        }
    };
    let zmienna_lekka = z.zmienna_lekka()?;
    z.ustaw_env(&zmienna_lekka, "1")?;
    z.ustaw_env(&zmienna_dodatkow, &wartosc)?;
    let bajty = miejsce(u, &app, &platforma, &nowe, z)?;
    let gb = z.gb(bajty as f64)?;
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

/// Dodaje polecenie `jarvo dodatki` do parsera argparse.
pub fn dodaj_polecenia<B: BudowniczyPolecenia>(sub: &mut B) -> Result<(), B::Blad> {
    sub.dodaj_parser(NAZWA_POLECENIA, POMOC_POLECENIA, OPIS_POLECENIA)?;
    sub.dodaj_nazwy("nazwy", "*", "nazwa", POMOC_NAZW)?;
    sub.dodaj_wszystkie("--wszystkie", "store_true", POMOC_WSZYSTKIE)?;
    sub.ustaw_funkcje()
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::Katalog;
    use serde_json::json;

    struct Atrapa {
        sekcje: Vec<String>,
        zostaje: Vec<i64>,
        app: PathBuf,
        lekka: bool,
        braki: Vec<(String, Vec<String>)>,
        ustawienia: Vec<(String, String)>,
        zmienna_lekka: String,
        zmienna_dodatkow: String,
        wszystkie: String,
        opcje: Vec<String>,
        kod_instaluj: i32,
        blad_braki: Option<Blad>,
        wypisane: Vec<(String, bool, bool)>,
        env: Vec<(String, String)>,
        potrzebne_wywolania: Vec<(PathBuf, String, Vec<(String, Vec<String>)>)>,
        gb_bajty: Vec<f64>,
        lista_teksty: Vec<String>,
        instaluj_wywolania: Vec<(PathBuf, bool, bool, bool)>,
        opcje_wywolania: usize,
        katalog_wywolania: usize,
    }

    impl Atrapa {
        fn nowa() -> Self {
            Atrapa {
                sekcje: vec![
                    "narzedzia".to_owned(),
                    "venvy".to_owned(),
                    "modele".to_owned(),
                    "kroki".to_owned(),
                    "zrodla_skilli".to_owned(),
                ],
                zostaje: Vec::new(),
                app: PathBuf::new(),
                lekka: false,
                braki: Vec::new(),
                ustawienia: Vec::new(),
                zmienna_lekka: "JARVO_LEKKA".to_owned(),
                zmienna_dodatkow: "JARVO_DODATKI".to_owned(),
                wszystkie: "wszystkie".to_owned(),
                opcje: Vec::new(),
                kod_instaluj: 0,
                blad_braki: None,
                wypisane: Vec::new(),
                env: Vec::new(),
                potrzebne_wywolania: Vec::new(),
                gb_bajty: Vec::new(),
                lista_teksty: Vec::new(),
                instaluj_wywolania: Vec::new(),
                opcje_wywolania: 0,
                katalog_wywolania: 0,
            }
        }
    }

    impl Zaleznosci for Atrapa {
        type Blad = Blad;

        fn sekcje_czesci(&mut self) -> Result<Vec<String>, Blad> {
            Ok(self.sekcje.clone())
        }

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
            self.katalog_wywolania += 1;
            Ok(self.app.clone())
        }

        fn jest_lekka(&mut self, _u: &Uklad) -> Result<bool, Blad> {
            Ok(self.lekka)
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

        fn gb(&mut self, bajty: f64) -> Result<String, Blad> {
            self.gb_bajty.push(bajty);
            let gb = bajty / 1024.0_f64.powi(3);
            let tekst = if gb.abs() >= 1.0 {
                format!("{gb:.1}")
            } else {
                format!("{gb:.2}")
            };
            Ok(tekst.replace('.', ","))
        }

        fn lista_dodatkow(&mut self, tekst: &str) -> Result<Vec<String>, Blad> {
            self.lista_teksty.push(tekst.to_owned());
            let mut wynik: Vec<String> = Vec::new();
            for czesc in tekst
                .to_lowercase()
                .split(|z: char| z == ',' || z == ';' || z.is_whitespace())
            {
                if !czesc.is_empty() && !wynik.iter().any(|x| x == czesc) {
                    wynik.push(czesc.to_owned());
                }
            }
            Ok(wynik)
        }

        fn ustawienia(&mut self, _u: &Uklad) -> Result<Vec<(String, String)>, Blad> {
            Ok(self.ustawienia.clone())
        }

        fn zmienna_lekka(&mut self) -> Result<String, Blad> {
            Ok(self.zmienna_lekka.clone())
        }

        fn zmienna_dodatkow(&mut self) -> Result<String, Blad> {
            Ok(self.zmienna_dodatkow.clone())
        }

        fn wszystkie_dodatki(&mut self) -> Result<String, Blad> {
            Ok(self.wszystkie.clone())
        }

        fn instaluj(
            &mut self,
            _u: &Uklad,
            app: &Path,
            autostart: bool,
            start: bool,
            bez_path: bool,
        ) -> Result<i32, Blad> {
            self.instaluj_wywolania
                .push((app.to_path_buf(), autostart, start, bez_path));
            Ok(self.kod_instaluj)
        }

        fn opcje_instalacji(&mut self, _u: &Uklad) -> Result<Vec<String>, Blad> {
            self.opcje_wywolania += 1;
            Ok(self.opcje.clone())
        }

        fn ustaw_env(&mut self, klucz: &str, wartosc: &str) -> Result<(), Blad> {
            self.env.push((klucz.to_owned(), wartosc.to_owned()));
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

    fn u_z_current(k: &Katalog, app: &Path) -> Uklad {
        let u = uklad_testowy(k);
        std::fs::create_dir_all(&u.program).unwrap();
        let current = json!({"app": app.to_string_lossy().into_owned()});
        std::fs::write(u.program.join("current.json"), current.to_string()).unwrap();
        u
    }

    #[test]
    fn platforma_jak_sciezki() {
        let oczekiwane = sciezki::platforma(None, None).ok();
        assert_eq!(platforma().unwrap(), oczekiwane);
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
        z.app = app.clone();
        z.lekka = true;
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
        z.lekka = false;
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
        z.lekka = true;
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
        z.lekka = true;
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
    fn opis_pelna_i_lekka() {
        assert_eq!(
            opis(&json!({"profil": "pełna", "dodatki": {}})).unwrap(),
            "pełna (wszystkie części instalacji)"
        );
        let st = json!({"profil": "lekka", "dodatki": {
            "dokumenty": {"opis": "pandoc", "jest": true, "brakuje": []},
            "narzedzia": {"opis": "venv", "jest": false, "brakuje": ["python312"]}
        }});
        assert_eq!(
            opis(&st).unwrap(),
            "lekka, dodatki: dokumenty; nie zainstalowane: narzedzia (jarvo dodatki <nazwa>)"
        );
        let st2 = json!({"profil": "lekka", "dodatki": {
            "dokumenty": {"opis": "pandoc", "jest": true, "brakuje": []}
        }});
        assert_eq!(opis(&st2).unwrap(), "lekka, dodatki: dokumenty");
        let st3 = json!({"profil": "lekka", "dodatki": {}});
        assert_eq!(opis(&st3).unwrap(), "lekka, dodatki: brak");
    }

    #[test]
    fn sprawdzenie_zwraca_profil_jako_informacje() {
        let k = Katalog::nowy();
        let app = app_z_manifestem(&k, sekcja_dodatkow_testowa());
        let u = uklad_testowy(&k);
        let mut z = Atrapa::nowa();
        z.app = app;
        z.lekka = true;
        z.braki = vec![
            ("dokumenty".to_owned(), Vec::new()),
            ("narzedzia".to_owned(), vec!["python312".to_owned()]),
        ];
        let w = sprawdzenie(&u, &mut z).unwrap();
        assert_eq!(w["nazwa"].as_str(), Some("profil instalacji"));
        assert_eq!(w["stan"].as_str(), Some("ok"));
        assert_eq!(w["rada"].as_str(), Some(""));
        assert_eq!(
            w["opis"].as_str(),
            Some("lekka, dodatki: dokumenty; nie zainstalowane: narzedzia (jarvo dodatki <nazwa>)")
        );
    }

    #[test]
    fn wypisz_liste_pokazuje_profil_dodatki_i_rozmiar() {
        let mut z = Atrapa::nowa();
        let st = json!({"profil": "lekka", "dodatki": {
            "dokumenty": {"opis": "pandoc", "jest": false, "brakuje": ["pandoc"],
                          "miejsce": 30 * 1024 * 1024},
            "narzedzia": {"opis": "venv narzędzi", "jest": true, "brakuje": []}
        }});
        wypisz_liste(&st, &mut z).unwrap();
        let linie: Vec<&str> = z.wypisane.iter().map(|(t, _, _)| t.as_str()).collect();
        assert_eq!(
            linie,
            vec![
                "Profil instalacji: lekka (JARVO_LEKKA=1 w <stan>/ustawienia.json)",
                "  [brak]  dokumenty  pandoc (ok. 0,03 GB na dysku)",
                "  [jest]  narzedzia  venv narzędzi",
                "Doinstalowanie: jarvo dodatki <nazwa> [<nazwa>…] albo jarvo dodatki --wszystkie.",
            ]
        );
        assert!(z.wypisane.iter().all(|(_, blad, flush)| !blad && !flush));
        assert_eq!(z.gb_bajty, vec![30.0 * 1024.0 * 1024.0]);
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

    #[test]
    fn polecenie_bez_instalacji() {
        let k = Katalog::nowy();
        let u = uklad_testowy(&k);
        let mut z = Atrapa::nowa();
        let kod = polecenie(&u, &[], false, &mut z).unwrap();
        assert_eq!(kod, 1);
        assert_eq!(z.katalog_wywolania, 0);
        assert_eq!(z.wypisane.len(), 1);
        assert!(z.wypisane[0].0.contains("nie jest zainstalowane"));
        assert!(z.wypisane[0].0.contains("JARVO_LEKKA=1 przed `bash`"));
        assert!(z.wypisane[0].1 && !z.wypisane[0].2);
    }

    #[test]
    fn polecenie_lista_nieznana_nazwa_i_pelna_instalacja() {
        let k = Katalog::nowy();
        let app = app_z_manifestem(&k, sekcja_dodatkow_testowa());
        let u = u_z_current(&k, &app);
        let mut z = Atrapa::nowa();
        z.app = app.clone();
        z.lekka = true;
        z.braki = vec![
            ("dokumenty".to_owned(), vec!["pandoc".to_owned()]),
            ("narzedzia".to_owned(), vec!["python312".to_owned()]),
        ];
        z.zostaje = vec![30 * 1024 * 1024];
        let kod = polecenie(&u, &[], false, &mut z).unwrap();
        assert_eq!(kod, 0);
        assert_eq!(z.katalog_wywolania, 1);
        assert!(
            z.wypisane
                .iter()
                .any(|(t, blad, _)| !blad && t.contains("Profil instalacji: lekka"))
        );
        assert!(
            z.wypisane
                .iter()
                .any(|(t, _, _)| t.contains("[brak]  dokumenty  pandoc (ok. 0,03 GB"))
        );
        assert_eq!(z.gb_bajty.len(), 2);

        let mut z = Atrapa::nowa();
        z.app = app.clone();
        z.lekka = true;
        let kod = polecenie(&u, &["ocr".to_owned()], false, &mut z).unwrap();
        assert_eq!(kod, 2);
        assert_eq!(z.wypisane.len(), 1);
        assert_eq!(
            z.wypisane[0].0,
            "Nie znam dodatku: ocr. Są: dokumenty, narzedzia (albo --wszystkie)."
        );
        assert!(z.wypisane[0].1);

        let mut z = Atrapa::nowa();
        z.app = app;
        z.lekka = false;
        let kod = polecenie(&u, &["dokumenty".to_owned()], false, &mut z).unwrap();
        assert_eq!(kod, 0);
        assert_eq!(
            z.wypisane[0].0,
            "To pełna instalacja: dodatki już w niej są (brakujące części naprawi `jarvo instaluj`)."
        );
        assert!(z.instaluj_wywolania.is_empty());
    }

    #[test]
    fn polecenie_doinstalowuje_instalatorem_z_opcjami() {
        let k = Katalog::nowy();
        let app = app_z_manifestem(&k, sekcja_dodatkow_testowa());
        let u = u_z_current(&k, &app);
        let mut z = Atrapa::nowa();
        z.app = app.clone();
        z.lekka = true;
        z.braki = vec![
            ("dokumenty".to_owned(), vec!["pandoc".to_owned()]),
            ("narzedzia".to_owned(), vec!["python312".to_owned()]),
        ];
        z.ustawienia = vec![("JARVO_DODATKI".to_owned(), "narzedzia".to_owned())];
        z.zostaje = vec![30 * 1024 * 1024];
        z.opcje = vec!["--bez-autostartu".to_owned()];
        let kod = polecenie(&u, &["dokumenty".to_owned()], false, &mut z).unwrap();
        assert_eq!(kod, 0);
        assert_eq!(
            z.env,
            vec![
                ("JARVO_LEKKA".to_owned(), "1".to_owned()),
                ("JARVO_DODATKI".to_owned(), "narzedzia,dokumenty".to_owned()),
            ]
        );
        assert_eq!(z.instaluj_wywolania, vec![(app.clone(), false, true, false)]);
        assert_eq!(z.opcje_wywolania, 1);
        assert_eq!(z.gb_bajty, vec![30.0 * 1024.0 * 1024.0]);
        let ostatni = z.wypisane.last().unwrap();
        assert_eq!(
            ostatni.0,
            "Doinstalowuję: dokumenty (ok. 0,03 GB na dysku). Instalator zostawia gotowe części i \
             uruchamia serwis od nowa."
        );
        assert!(!ostatni.1 && ostatni.2);

        let mut z = Atrapa::nowa();
        z.app = app.clone();
        z.lekka = true;
        z.braki = vec![
            ("dokumenty".to_owned(), vec!["pandoc".to_owned()]),
            ("narzedzia".to_owned(), vec!["python312".to_owned()]),
        ];
        z.ustawienia = vec![("JARVO_DODATKI".to_owned(), "narzedzia".to_owned())];
        z.zostaje = vec![30 * 1024 * 1024];
        z.opcje = vec!["--bez-path".to_owned(), "--bez-startu".to_owned()];
        let kod = polecenie(&u, &[], true, &mut z).unwrap();
        assert_eq!(kod, 0);
        assert_eq!(
            z.env,
            vec![
                ("JARVO_LEKKA".to_owned(), "1".to_owned()),
                ("JARVO_DODATKI".to_owned(), "wszystkie".to_owned()),
            ]
        );
        assert_eq!(z.instaluj_wywolania, vec![(app, true, false, true)]);
        assert!(
            z.wypisane
                .last()
                .unwrap()
                .0
                .starts_with("Doinstalowuję: dokumenty, narzedzia (ok. 0,03 GB")
        );

        let mut z = Atrapa::nowa();
        z.app = app_z_manifestem(&k, sekcja_dodatkow_testowa());
        z.lekka = true;
        z.braki = vec![
            ("dokumenty".to_owned(), Vec::new()),
            ("narzedzia".to_owned(), vec!["python312".to_owned()]),
        ];
        let kod = polecenie(&u, &["dokumenty".to_owned()], false, &mut z).unwrap();
        assert_eq!(kod, 0);
        assert_eq!(z.wypisane.last().unwrap().0, "Już są: dokumenty.");
        assert!(z.instaluj_wywolania.is_empty());
        assert_eq!(z.opcje_wywolania, 0);
        assert!(z.lista_teksty.iter().any(|t| t == "dokumenty"));
    }

    #[derive(Default)]
    struct BudowniczyAtrapa {
        parser: Option<(String, String, String)>,
        nazwy: Option<(String, String, String, String)>,
        wszystkie: Option<(String, String, String)>,
        funkcja: bool,
    }

    impl BudowniczyPolecenia for BudowniczyAtrapa {
        type Blad = ();

        fn dodaj_parser(&mut self, nazwa: &str, help: &str, opis: &str) -> Result<(), ()> {
            self.parser = Some((nazwa.to_owned(), help.to_owned(), opis.to_owned()));
            Ok(())
        }

        fn dodaj_nazwy(&mut self, nazwa: &str, nargs: &str, metavar: &str, help: &str) -> Result<(), ()> {
            self.nazwy = Some((nazwa.to_owned(), nargs.to_owned(), metavar.to_owned(), help.to_owned()));
            Ok(())
        }

        fn dodaj_wszystkie(&mut self, nazwa: &str, action: &str, help: &str) -> Result<(), ()> {
            self.wszystkie = Some((nazwa.to_owned(), action.to_owned(), help.to_owned()));
            Ok(())
        }

        fn ustaw_funkcje(&mut self) -> Result<(), ()> {
            self.funkcja = true;
            Ok(())
        }
    }

    #[test]
    fn dodaj_polecenia_ma_teksty_i_argumenty() {
        let mut b = BudowniczyAtrapa::default();
        dodaj_polecenia(&mut b).unwrap();
        assert_eq!(
            b.parser,
            Some((
                "dodatki".to_owned(),
                "dodatki lekkiej instalacji: lista albo doinstalowanie (ocr, lektor, media…)".to_owned(),
                "Bez nazw: profil instalacji i dodatki z miejscem na dysku. Z nazwami albo --wszystkie: \
                 doinstalowanie bez ponownej instalacji (instalator aktywnej wersji z opcjami tej instalacji; \
                 wybór zostaje na `jarvo update`)."
                    .to_owned(),
            ))
        );
        assert_eq!(
            b.nazwy,
            Some((
                "nazwy".to_owned(),
                "*".to_owned(),
                "nazwa".to_owned(),
                "dodatki do doinstalowania (lista: jarvo dodatki)".to_owned(),
            ))
        );
        assert_eq!(
            b.wszystkie,
            Some((
                "--wszystkie".to_owned(),
                "store_true".to_owned(),
                "wszystkie dodatki (także te, które dojdą w nowych wersjach)".to_owned(),
            ))
        );
        assert!(b.funkcja);
        assert_eq!(POLECENIE, "jarvo dodatki");
    }
}
